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

const isUnknown = (status: string) => !status || status === 'UNKNOWN'

/**
 * Why it is no longer the merge that was asked about: one now, or one later.
 * `gh` decides that by itself, so a question about later could merge now.
 * `whyNot`: what is in the way, as it stands now.
 */
export function otherStep(
  asked: Pick<MergeFacts, 'status'>,
  now: Pick<MergeFacts, 'status'>,
  whyNot: string | null,
): string | null {
  if (isUnknown(now.status))
    return 'GitHub is still working out whether something is missing. Nothing was merged. Try again in a moment.'
  if (nothingMissing(now) === nothingMissing(asked)) return null
  return nothingMissing(now)
    ? 'Nothing is missing any more, so GitHub would have merged it at once. Nothing was merged. You can merge it now.'
    : `${whyNot ?? 'Something it needs is missing now.'} Nothing was merged.`
}

/** What GitHub or its rules have against a merge now. */
export function mergeBlocked({
  mergeable,
  status,
  review,
  base,
}: Omit<MergeFacts, 'head'>): string | null {
  if (mergeable === 'CONFLICTING' || status === 'DIRTY')
    return `It conflicts with ${base}.`
  if (status === 'BEHIND')
    return `Its branch is behind ${base} and has to be updated first.`
  if (nothingMissing({ status })) return null
  if (review === 'REVIEW_REQUIRED') return 'A review is missing.'
  if (review === 'CHANGES_REQUESTED') return 'A reviewer asked for changes.'
  return `GitHub doesn't let it in: a rule of ${base} isn't met, or this account may not merge there.`
}
