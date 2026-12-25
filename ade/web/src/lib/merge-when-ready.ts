/**
 * "Merge when ready": GitHub merges a pull request by itself once nothing is
 * missing any more. The person is asked first, with the commit and the branch
 * the row shows, and only those are handed over.
 */
import {
  type GhPullRequest,
  type GhRunner,
  type PullRequestRef,
  runGh,
} from './chat-aside'
import {
  autoMergeLabel,
  autoMergeWaits,
  type MergeStep,
  methodLabel,
  refusal,
  sureLabel,
} from './merge-button'
import {
  type AskedMerge,
  changedSince,
  type MergeFacts,
  nothingMissing,
} from './pull-request-button'

/** With nothing missing GitHub doesn't wait: then it is a merge now. */
const stepOf = (facts: MergeFacts): MergeStep =>
  nothingMissing(facts) ? 'merge' : 'turn-on-auto-merge'

/** What is said before "Merge when ready" is turned on. ponytail: it
 * squashes, as these repositories do; one that forbids it says so. */
export function mergeQuestion(pr: PullRequestRef, facts: MergeFacts) {
  const { head, base } = facts
  const does = stepOf(facts)
  const now = does === 'merge'
  const commit = head.slice(0, 7)
  const how = now ? methodLabel('squash') : autoMergeLabel('squash')
  const what = `${how}: ${pr.repo}#${pr.number}, commit ${commit} into ${base}.`
  return {
    /** What the second click does. */
    question: sureLabel(does, head, base, 'github'),
    /** What the question leaves out. */
    note: now
      ? 'It is squashed and merged now.'
      : `Now at ${commit}, squashed.`,
    /** All of it, before the first click too. */
    what: now ? what : `${what} ${autoMergeWaits('github')}`,
  }
}

/** Why it is no longer what was asked about, as GitHub has it now. */
async function whyNotAnyMore(
  gh: GhRunner,
  pr: PullRequestRef,
  asked: AskedMerge,
): Promise<string | null> {
  const out = await gh([
    'pr',
    'view',
    String(pr.number),
    '-R',
    pr.repo,
    '--json',
    'state,isDraft,headRefOid,baseRefName',
  ])
  let now: Partial<GhPullRequest> | null = null
  try {
    now = JSON.parse(out?.stdout ?? '') as Partial<GhPullRequest>
  } catch {
    // Said below: without an answer nobody can say what would be merged.
  }
  if (!now?.state || !now.headRefOid || !now.baseRefName)
    return 'GitHub did not say how it stands. Nothing was merged.'
  if (now.state.toUpperCase() !== 'OPEN')
    return `It is ${now.state.toLowerCase()} already.`
  if (now.isDraft) return 'It is a draft.'
  return changedSince(asked, { head: now.headRefOid, base: now.baseRefName })
}

/**
 * Hand it over to GitHub, if it still is what the question showed; the error
 * text, or null when it went through. GitHub itself refuses a newer commit,
 * but not another branch to go into.
 */
export async function mergeWhenReady(
  gh: GhRunner,
  pr: PullRequestRef,
  asked: MergeFacts,
): Promise<string | null> {
  const changed = await whyNotAnyMore(gh, pr, asked)
  if (changed) return changed
  const does = stepOf(asked)
  const error = await runGh(gh, [
    'pr',
    'merge',
    String(pr.number),
    '-R',
    pr.repo,
    // Whoever was asked about a merge now didn't agree to one later, with
    // whatever is pushed until then: GitHub refuses that one instead.
    ...(does === 'merge' ? [] : ['--auto']),
    '--squash',
    '--match-head-commit',
    asked.head,
  ])
  return error && refusal(does, error)
}
