/**
 * "Merge when ready": GitHub merges a pull request by itself once nothing is
 * missing any more. The person is asked first, with the commit and the branch
 * the row shows, and only those are handed over.
 */
import {
  type GhRunner,
  type PullRequestRef,
  readPullRequest,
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
  changedSince,
  type MergeFacts,
  mergeBlocked,
  nothingMissing,
  otherStep,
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
    question: sureLabel(does, {
      commit: head,
      base,
      method: 'squash',
      provider: 'github',
    }),
    /** What the question leaves out. */
    note: now ? 'It is merged now.' : `Now at ${commit}.`,
    /** All of it, before the first click too. */
    what: now ? what : `${what} ${autoMergeWaits('github')}`,
  }
}

/** Why it is no longer what was asked about, as GitHub has it now. */
async function whyNotAnyMore(
  gh: GhRunner,
  pr: PullRequestRef,
  asked: MergeFacts,
): Promise<string | null> {
  const read = await readPullRequest(gh, pr)
  if ('problem' in read || !read.merge)
    return 'GitHub did not say how it stands. Nothing was merged.'
  if (read.state === 'draft') return 'It is a draft.'
  if (read.state !== 'open') return `It is ${read.state} already.`
  return (
    changedSince(asked, read.merge) ??
    otherStep(asked, read.merge, mergeBlocked(read.merge))
  )
}

/**
 * Hand it over to GitHub, if it still is what the question showed; the error
 * text, or null when it went through. GitHub itself refuses a newer commit,
 * but not another branch to go into, and it merges at once what was meant for
 * later. Between this look and the merge a moment stays.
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
    // whatever is pushed until then: without `--auto` GitHub refuses that one.
    // Not where the branch has a merge queue: `gh` puts it in, now or later.
    ...(does === 'merge' ? [] : ['--auto']),
    '--squash',
    '--match-head-commit',
    asked.head,
  ])
  return error && refusal(does, error)
}
