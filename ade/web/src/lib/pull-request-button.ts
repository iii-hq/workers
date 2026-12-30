// Adapted from T3 Code
// (apps/web/src/components/pullRequest/pullRequestDetail.logic.ts).
// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.

/** Which one button a pull request's row has: the thing to do next. */
import { isOver, type PullRequestRow } from '@/lib/chat-aside'
import type { ChecksState } from '@/lib/pull-request-checks'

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

export type PullRequestButton =
  /** `blocked`: why nobody can say whether that is still the thing to do. */
  | { kind: 'resolve' | 'ready' | 'fix'; blocked?: string }
  /** The agent is on it already: said in the place of Fix and Resolve. */
  | { kind: 'auto-fix' }
  /** `blocked`: why it can't be merged now. */
  | { kind: 'merge'; blocked: string | null }

/**
 * Why nothing is done from this row: a newer read is under way or got no
 * answer. Null when it shows the newest there is.
 */
export const whyOld = (
  pr: Pick<PullRequestRow, 'isOld' | 'problem'>,
): string | null => (pr.isOld ? (pr.problem ?? 'reading…') : null)

/** Nobody says how its checks stand now: what is shown was the case before. */
export const checksUnread = (
  pr: Pick<PullRequestRow, 'checksRead' | 'checksOld'>,
): boolean => pr.checksRead === false || pr.checksOld === true

/** The next thing to do; grey, with the reason, on a row that is old. */
export function pullRequestButton(
  pr: PullRequestRow,
  context: { autoFix: boolean; onTopOf?: number },
): PullRequestButton | null {
  const button = nextThing(pr, context)
  const old = whyOld(pr)
  return old && button && button.kind !== 'auto-fix'
    ? { ...button, blocked: old }
    : button
}

/** Conflicts first, then draft, failing checks, and only then the merge. */
function nextThing(
  pr: PullRequestRow,
  {
    autoFix,
    /** The open pull request whose branch this one goes into. */
    onTopOf,
  }: { autoFix: boolean; onTopOf?: number },
): PullRequestButton | null {
  const { merge } = pr
  if (pr.state !== 'open' && pr.state !== 'draft') return null
  // Nobody knows how it stands: no button that says otherwise.
  if (!merge || (checksUnread(pr) && !pr.isOld)) return null
  if (isConflicting(merge)) return { kind: autoFix ? 'auto-fix' : 'resolve' }
  if (pr.state === 'draft') return { kind: 'ready' }
  if (pr.checks === 'fail') return { kind: autoFix ? 'auto-fix' : 'fix' }
  // GitHub merges it by itself, or it isn't known yet whether it can.
  if (pr.checks === 'pending' || pr.autoMerge || isUnknown(merge)) return null
  return { kind: 'merge', blocked: mergeBlocked(merge, onTopOf) }
}

function isConflicting({
  mergeable,
  status,
}: Pick<MergeFacts, 'mergeable' | 'status'>): boolean {
  return mergeable === 'CONFLICTING' || status === 'DIRTY'
}

function isUnknown({
  mergeable,
  status,
}: Pick<MergeFacts, 'mergeable' | 'status'>): boolean {
  return mergeable !== 'MERGEABLE' || status === 'UNKNOWN' || !status
}

/**
 * GitHub blocks it and doesn't say why. Right after the last check passed that
 * can be over a moment later.
 */
export const isBlockedForNoReason = ({
  status,
  review,
}: Pick<MergeFacts, 'status' | 'review'>): boolean =>
  status === 'BLOCKED' &&
  review !== 'REVIEW_REQUIRED' &&
  review !== 'CHANGES_REQUESTED'

/** Why it can't be merged now, in words; null when it can. */
export function whyNoMerge(
  merge: Omit<MergeFacts, 'head'>,
  checks: ChecksState | null,
  onTopOf?: number,
): string | null {
  if (isConflicting(merge)) return `It conflicts with ${merge.base}.`
  if (checks === 'fail') return 'A check failed.'
  if (checks === 'pending') return 'Its checks are running.'
  if (isUnknown(merge))
    return 'GitHub is still working out whether it can be merged. Try again in a moment.'
  return mergeBlocked(merge, onTopOf)
}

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
  if (!now.status || now.status === 'UNKNOWN')
    return 'GitHub is still working out whether something is missing. Nothing was merged. Try again in a moment.'
  if (nothingMissing(now) === nothingMissing(asked)) return null
  return nothingMissing(now)
    ? 'Nothing is missing any more, so GitHub would have merged it at once. Nothing was merged. You can merge it now.'
    : `${whyNot ?? 'Something it needs is missing now.'} Nothing was merged.`
}

/**
 * The same for a question about `asked`, as the row is by now. The question
 * reads anew, at `asked.at`: a row from an earlier read says nothing newer.
 */
export function whyNoLonger(
  pr: PullRequestRow | undefined,
  asked: AskedMerge & { at: number },
  onTopOf?: number,
): string | null {
  if (!pr) return null
  if (isOver(pr)) return `It is ${pr.state} now.`
  if (pr.isOld && !pr.problem) return 'It is being read again.'
  if (pr.isOld || checksUnread(pr))
    return "GitHub doesn't answer now, so nobody knows how it stands."
  const isNewer = (pr.readAt ?? 0) > asked.at
  if (!pr.merge) {
    if (isNewer) return 'GitHub did not say how it stands.'
    return onTopOf === undefined ? null : buildsOn(onTopOf)
  }
  if (pr.state !== 'open') return `It is a ${pr.state} now.`
  return (
    (isNewer ? changedSince(asked, pr.merge) : null) ??
    whyNoMerge(pr.merge, pr.checks, onTopOf)
  )
}

export const buildsOn = (number: number) =>
  `It builds on #${number}, which has to go in first.`

/** What GitHub or its rules have against a merge now. */
export function mergeBlocked(
  { status, review, base }: Pick<MergeFacts, 'status' | 'review' | 'base'>,
  onTopOf?: number,
): string | null {
  if (onTopOf !== undefined) return buildsOn(onTopOf)
  if (status === 'BEHIND')
    return `Its branch is behind ${base} and has to be updated first.`
  if (nothingMissing({ status })) return null
  if (review === 'REVIEW_REQUIRED') return 'A review is missing.'
  if (review === 'CHANGES_REQUESTED') return 'A reviewer asked for changes.'
  return `GitHub doesn't let it in: a rule of ${base} isn't met, or this account may not merge there.`
}

/**
 * The open pull request of the same repository `pr` is built on. A fork's
 * branch is never one that `pr` goes into, even with the same name.
 */
export function builtOn(
  pr: Pick<PullRequestRow, 'repo' | 'number' | 'merge'>,
  rows: readonly PullRequestRow[],
  /** The branch it goes into, where a later read than the row's named it. */
  base = pr.merge?.base,
): number | undefined {
  return rows.find(
    (other) =>
      other.repo === pr.repo &&
      other.number !== pr.number &&
      (other.state === 'open' || other.state === 'draft') &&
      !other.isFork &&
      other.headRefName !== null &&
      other.headRefName === base,
  )?.number
}
