/**
 * Merging a pull request, now or "when ready", which GitHub does by itself
 * once nothing is missing any more. The person is asked first, about the pull
 * request as it is at that moment, and only the commit they were shown is
 * handed over.
 */
import { getChatCapabilities } from '@/lib/chat-capabilities'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import {
  type AskedMerge,
  changedSince,
  type MergeFacts,
  nothingMissing,
  otherStep,
  whyNoMerge,
} from '@/lib/pull-request-button'
import {
  type GhPullRequest,
  type GhRunner,
  NOT_YET,
  type PullRequestRef,
  readPullRequest,
  runGh,
} from './chat-aside'
import {
  autoMergeLabel,
  autoMergeWaits,
  type MergeStep,
  methodLabel,
  QUEUE_WAITS,
  refusal,
  sureLabel,
} from './merge-button'

/** `queue`: the target branch has a merge queue, which has its own way. */
export type MergeMethod = 'squash' | 'merge' | 'rebase' | 'queue'

/** What the question is about. */
export interface MergeSubject {
  title: string
  /** The newest commit, whole. */
  head: string
  /** The branch it goes into. */
  base: string
  /** Where it comes from; a fork's with its owner. */
  branch: string
  /** Null when GitHub did not say. */
  checks: MergeChecks | null
  /** GitHub's mergeStateStatus. */
  status: string
  /** Why it can't be merged now; null when it can. */
  blocked: string | null
}

interface MergeChecks {
  passed: number
  failed: number
  running: number
  skipped: number
}

interface MergeFields extends GhPullRequest {
  headRefOid?: string
  baseRefName?: string
  isCrossRepository?: boolean
  headRepositoryOwner?: { login?: string } | null
}

const FIELDS =
  'number,title,url,state,isDraft,headRefName,headRefOid,baseRefName,isCrossRepository,headRepositoryOwner,mergeable,mergeStateStatus,reviewDecision'

/** The pull request as GitHub has it now, or why it can't be merged. */
export async function readMergeSubject(
  gh: GhRunner,
  pr: PullRequestRef,
): Promise<MergeSubject | { problem: string }> {
  const target = [String(pr.number), '-R', pr.repo, '--json']
  const [out, checks] = await Promise.all([
    gh(['pr', 'view', ...target, FIELDS]),
    gh(['pr', 'checks', ...target, 'bucket']),
  ])
  let now: MergeFields | null = null
  try {
    now = JSON.parse(out?.stdout ?? '') as MergeFields
  } catch {
    // Said below: without an answer nobody can say what would be merged.
  }
  if (!now?.headRefOid || !now.baseRefName) {
    return { problem: 'GitHub did not say how it stands. Nothing was merged.' }
  }
  if (now.state.toUpperCase() !== 'OPEN') {
    return { problem: `It is ${now.state.toLowerCase()} already.` }
  }
  if (now.isDraft) return { problem: 'It is a draft.' }
  const owner = now.isCrossRepository && now.headRepositoryOwner?.login
  const branch = now.headRefName ?? ''
  const counted = countChecks(checks)
  return {
    title: now.title,
    head: now.headRefOid,
    base: now.baseRefName,
    branch: owner ? `${owner}:${branch}` : branch,
    checks: counted,
    status: now.mergeStateStatus ?? '',
    blocked: whyNotNow(now, counted),
  }
}

function whyNotNow(
  now: MergeFields,
  checks: MergeChecks | null,
): string | null {
  if (!checks) return 'Its checks could not be read.'
  return whyNoMerge(
    {
      mergeable: now.mergeable ?? '',
      status: now.mergeStateStatus ?? '',
      review: now.reviewDecision ?? '',
      base: now.baseRefName ?? '',
    },
    checks.failed > 0 ? 'fail' : checks.running > 0 ? 'pending' : null,
  )
}

/** What `github::item` says of a pull request, as far as a merge goes. */
interface MergeItem {
  pull: { methods: string[]; queue: boolean } | null
  can: { merge: boolean }
  /** Why this is an earlier answer: GitHub gave no new one. */
  late?: { message: string } | null
}

const NOT_KNOWN = 'Nothing was merged. Try again.'

/**
 * How the repository lets it in, or why it isn't merged. Without the function
 * it is squashed, and GitHub's own refusal has to say the rest; with it nothing
 * is guessed: the repository's way, its queue and whether this account may.
 */
export async function readMergeRules(
  pr: PullRequestRef,
): Promise<{ method: MergeMethod } | { problem: string }> {
  if (!getChatCapabilities().pullRequestItem) return { method: 'squash' }
  try {
    const client = await getIiiClient()
    const { pull, can, late } = await client.call<MergeItem>(
      'github::item',
      { repo: pr.repo, number: pr.number, fresh: true },
      { timeoutMs: 20_000 },
    )
    if (late) throw new Error(late.message.replace(/\.$/, ''))
    if (!pull)
      return {
        problem: `GitHub didn't say how ${pr.repo} merges. ${NOT_KNOWN}`,
      }
    if (!can.merge) return { problem: 'This account may not merge there.' }
    if (pull.queue) return { method: 'queue' }
    const method = pull.methods.find((name): name is MergeMethod =>
      Object.hasOwn(IN_WORDS, name),
    )
    return method
      ? { method }
      : { problem: `${pr.repo} allows no way to merge that is known here.` }
  } catch (err) {
    return {
      problem: `Couldn't read how ${pr.repo} merges: ${errText(err)}. ${NOT_KNOWN}`,
    }
  }
}

const IN_WORDS: Record<MergeMethod, string> = {
  squash: 'squashed into one commit',
  merge: 'with a merge commit',
  rebase: 'its commits rebased onto it',
  queue: 'through the merge queue there, when its turn comes',
}

/**
 * `gh pr checks` exits with an error for failing and for running checks too,
 * so its answer counts, not its code. Without any check it answers nothing
 * and says so in words; any other silence is no answer.
 */
function countChecks(out: Awaited<ReturnType<GhRunner>>): MergeChecks | null {
  let rows: { bucket?: string }[] | null = null
  try {
    rows = JSON.parse(out?.stdout ?? '') as { bucket?: string }[]
  } catch {
    if (/no checks reported/i.test(out?.stderr ?? '')) rows = []
  }
  if (!rows) return null
  const count = (...buckets: string[]) =>
    rows.filter(({ bucket }) => buckets.includes(bucket ?? '')).length
  return {
    passed: count('pass'),
    failed: count('fail', 'cancel'),
    running: count('pending'),
    skipped: count('skipping'),
  }
}

function checksInWords(checks: MergeChecks | null) {
  if (!checks) return 'Its checks could not be read.'
  const { passed, failed, running, skipped } = checks
  const parts = [
    failed && `${failed} failed`,
    running && `${running} running`,
    passed && `${passed} passed`,
    skipped && `${skipped} skipped`,
  ].filter(Boolean)
  return parts.length > 0 ? `Checks: ${parts.join(', ')}.` : 'No checks ran.'
}

const from = ({ title, head, base, branch }: MergeSubject) =>
  `“${title}”, commit ${head.slice(0, 7)}, goes from ${branch} into ${base}`

/** The question before a merge now. */
export function mergeNowQuestion(
  pr: PullRequestRef,
  subject: MergeSubject,
  method: MergeMethod,
) {
  return {
    title: `Merge ${pr.repo}#${pr.number}?`,
    description: `${from(subject)}, ${IN_WORDS[method]}. ${checksInWords(subject.checks)}`,
  }
}

/** It again, if it still is what the question showed. GitHub itself only
    refuses a newer commit, not another branch to go into. */
async function readAgain(gh: GhRunner, pr: PullRequestRef, asked: AskedMerge) {
  const now = await readMergeSubject(gh, pr)
  const problem = 'problem' in now ? now.problem : changedSince(asked, now)
  return problem === null ? now : { problem }
}

/**
 * Merge it now, if it still is what the question showed. Returns what the
 * person has to know, or null when it went through.
 */
export async function mergeNow(
  gh: GhRunner,
  pr: PullRequestRef,
  asked: AskedMerge,
  method: MergeMethod,
): Promise<string | null> {
  const [now, rules] = await Promise.all([
    readAgain(gh, pr, asked),
    readMergeRules(pr),
  ])
  if ('problem' in now) return now.problem
  if (now.blocked) return `${now.blocked} Nothing was merged.`
  if ('problem' in rules) return rules.problem
  if (rules.method !== method)
    return `It would be merged another way now: ${IN_WORDS[rules.method]}. Nothing was merged. Look at it first.`
  const error = await runGh(gh, [
    'pr',
    'merge',
    String(pr.number),
    '-R',
    pr.repo,
    // `gh` puts it into the queue, and says that the queue chooses the way.
    ...(method === 'queue' ? ['--auto', '--squash'] : [`--${method}`]),
    '--match-head-commit',
    asked.head,
  ])
  // The queue was in the question already.
  return error || method === 'queue' ? error : stillOpen(gh, pr)
}

/** `gh` is as happy with a place in a merge queue as with a merge, and doesn't
 * say which it was. */
async function stillOpen(gh: GhRunner, pr: PullRequestRef) {
  const after = await readPullRequest(gh, pr)
  return 'state' in after && after.state === 'open' ? NOT_YET : null
}

/** With nothing missing GitHub doesn't wait: then it is a merge now. */
const stepOf = (facts: MergeFacts): MergeStep =>
  nothingMissing(facts) ? 'merge' : 'turn-on-auto-merge'

/** What is said before "Merge when ready" is turned on. ponytail: it
 * squashes, as these repositories do; one that forbids it says so. */
export function mergeQuestion(
  pr: PullRequestRef,
  facts: MergeFacts,
  /** The branch has a merge queue, which has its own way to merge. */
  queues = false,
) {
  const { head, base } = facts
  const does = stepOf(facts)
  const now = does === 'merge'
  const commit = head.slice(0, 7)
  const how = !now
    ? autoMergeLabel(queues ? null : 'squash')
    : queues
      ? 'Add to the merge queue'
      : methodLabel('squash')
  const waits = now ? '' : autoMergeWaits('github', queues)
  // `gh pr view` doesn't tell whether there is one.
  const queue = queues
    ? QUEUE_WAITS
    : `If ${base} has a merge queue, it goes in there instead.`
  const what = `${how}: ${pr.repo}#${pr.number}, commit ${commit} into ${base}.`
  return {
    /** What the second click does. */
    question: sureLabel(does, {
      commit: head,
      base,
      method: 'squash',
      provider: 'github',
      queues,
    }),
    /** What the question leaves out. */
    note: !now
      ? `Now at ${commit}.`
      : queues
        ? 'It is merged when its turn comes.'
        : `Merges at once. ${queue}`,
    /** All of it, before the first click too. */
    what: [what, waits, now || !queues ? queue : ''].filter(Boolean).join(' '),
  }
}

/**
 * Hand it over to GitHub, if it still is what the question showed. Returns what
 * the person has to know, or null when it went through. GitHub itself refuses a
 * newer commit, but not another branch to go into, and it merges at once what
 * was meant for later. Between this look and the merge a moment stays.
 */
export async function mergeWhenReady(
  gh: GhRunner,
  pr: PullRequestRef,
  asked: MergeFacts,
  /** The question said that it goes into the merge queue. */
  queues = false,
  /** That queue turned out to be gone. */
  onNoQueue?: () => void,
): Promise<string | null> {
  const [now, rules] = await Promise.all([
    readAgain(gh, pr, asked),
    readMergeRules(pr),
  ])
  if ('problem' in now) return now.problem
  if ('problem' in rules) return rules.problem
  // The other way round the question says that it may go into one.
  if (queues && rules.method !== 'queue') {
    onNoQueue?.()
    return `${now.base} has no merge queue any more, so it would not wait its turn. Nothing was merged. Look at it first.`
  }
  const other = otherStep(asked, now, now.blocked)
  if (other) return other
  const does = stepOf(asked)
  if (does === 'merge' && !now.checks) return `${now.blocked} ${NOT_KNOWN}`
  const error = await runGh(gh, [
    'pr',
    'merge',
    String(pr.number),
    '-R',
    pr.repo,
    // Whoever was asked about a merge now didn't agree to one later, with
    // whatever is pushed until then: without `--auto` GitHub refuses that one.
    // Not where the branch has a merge queue: `gh` puts it in, now or later.
    ...(does === 'merge' ? [] : ['--auto']),
    '--squash',
    '--match-head-commit',
    asked.head,
  ])
  if (error) return refusal(does, error)
  return does === 'merge' && !queues ? stillOpen(gh, pr) : null
}
