/** How a pull request stands for a merge, and what a click on it was about. */

/** How it stands for a merge, as GitHub said with the row's own read. */
export interface MergeFacts {
  /** MERGEABLE, CONFLICTING, or UNKNOWN while GitHub works it out. */
  mergeable: string
  /** GitHub's mergeStateStatus: CLEAN, BLOCKED, BEHIND… */
  status: string
  /** APPROVED, REVIEW_REQUIRED, CHANGES_REQUESTED, or nothing. */
  review: string
  base: string
  /** The newest commit. */
  head: string
}

/** Nothing it requires is missing: GitHub merges it at once when told to. */
export const nothingMissing = ({ status }: Pick<MergeFacts, 'status'>) =>
  ['CLEAN', 'HAS_HOOKS', 'UNSTABLE'].includes(status)

const newerCommit = (head: string) =>
  `A newer commit, ${head.slice(0, 7)}, was pushed meanwhile. Nothing was merged. Look at it first.`

const otherBase = (asked: string, now: string) =>
  `It goes into ${now} now, no longer into ${asked}. Nothing was merged. Look at it first.`

/** The commit and the branch it goes into: what a question asked about. */
export type AskedMerge = Pick<MergeFacts, 'head' | 'base'>

/** Why `now` is no longer what was asked about. */
export function changedSince(asked: AskedMerge, now: AskedMerge) {
  if (now.head !== asked.head) return newerCommit(now.head)
  return now.base === asked.base ? null : otherBase(asked.base, now.base)
}
