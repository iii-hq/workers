/**
 * "Merge when ready": GitHub merges a pull request by itself once nothing is
 * missing any more. The person is asked first, about the pull request as it
 * is at that moment, and only the commit they were shown is handed over.
 */
import {
  type GhPullRequest,
  type GhRunner,
  type PullRequestRef,
  runGh,
} from './chat-aside'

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
  'number,title,url,state,isDraft,headRefName,headRefOid,baseRefName,isCrossRepository,headRepositoryOwner'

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
  return {
    title: now.title,
    head: now.headRefOid,
    base: now.baseRefName,
    branch: owner ? `${owner}:${branch}` : branch,
    checks: countChecks(checks),
  }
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

/** The question, with everything the answer stands for. */
export function mergeQuestion(pr: PullRequestRef, subject: MergeSubject) {
  const { title, head, base, branch, checks } = subject
  return {
    title: `Merge ${pr.repo}#${pr.number} when it is ready?`,
    description: [
      `“${title}”, commit ${head.slice(0, 7)}, goes from ${branch} into ${base}, squashed into one commit unless a merge queue there does it its own way.`,
      checksInWords(checks),
      'GitHub merges it by itself as soon as nothing it requires is missing, which can be right now. What people with write access push until then goes in too.',
    ].join(' '),
  }
}

/**
 * Hand it over to GitHub, if it still is what the question showed; the error
 * text, or null when it went through. GitHub itself refuses a newer commit,
 * but not another branch to go into. ponytail: it squashes, as these
 * repositories do; one that forbids it says so.
 */
export async function mergeWhenReady(
  gh: GhRunner,
  pr: PullRequestRef,
  { head, base }: Pick<MergeSubject, 'head' | 'base'>,
): Promise<string | null> {
  const now = await readMergeSubject(gh, pr)
  if ('problem' in now) return now.problem
  if (now.head !== head)
    return `A newer commit, ${now.head.slice(0, 7)}, was pushed meanwhile. Close this and look at it first.`
  if (now.base !== base)
    return `It goes into ${now.base} now, no longer into ${base}. Close this and look at it first.`
  return runGh(gh, [
    'pr',
    'merge',
    String(pr.number),
    '-R',
    pr.repo,
    '--auto',
    '--squash',
    '--match-head-commit',
    head,
  ])
}
