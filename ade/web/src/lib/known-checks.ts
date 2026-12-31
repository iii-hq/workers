/**
 * The checks of pull requests as this page last read them, by pull request.
 * One pull request shows in several places (the Context panel, a link in a
 * message): one of them reads, all of them say the same.
 */
import type { PullRequestRef, PullRequestSource } from './chat-aside'
import {
  type CheckBucket,
  type CheckCounts,
  countChecks,
} from './pull-request-checks'

/** Nobody claims "9 of 22 running" of a reading older than this. More than the
    two minutes in which ended checks are read again, so they don't blink. */
export const KNOWN_FOR_MS = 150_000
/** Two places that want the same checks this close together share one answer. */
const SHARED_FOR_MS = 15_000

const known = new Map<
  string,
  { counts: CheckCounts; expires: ReturnType<typeof setTimeout> }
>()
const asked = new Map<
  string,
  { at: number; answer: Promise<CheckBucket[] | null> }
>()
const listeners = new Set<() => void>()

/** The one spelling of a pull request, as `pullRequestKey` has it. */
const keyOf = ({ repo, number }: Pick<PullRequestRef, 'repo' | 'number'>) =>
  `${repo.toLowerCase()}#${number}`

function tell() {
  for (const listener of listeners) listener()
}

/** What was just read. Null: the pull request has no checks. */
export function noteChecks(
  pr: Pick<PullRequestRef, 'repo' | 'number'>,
  counts: CheckCounts | null,
): void {
  const key = keyOf(pr)
  const before = known.get(key)
  if (!counts && !before) return
  clearTimeout(before?.expires)
  known.delete(key)
  if (counts) {
    const expires = setTimeout(() => {
      known.delete(key)
      tell()
    }, KNOWN_FOR_MS)
    known.set(key, { counts, expires })
  }
  tell()
}

/**
 * Reads the checks through `read`, once for all who ask at about the same
 * time, and notes them for everyone. `fresh`: something changed, so an answer
 * from before doesn't do.
 */
export function readSharedChecks(
  pr: Pick<PullRequestRef, 'repo' | 'number'>,
  read: () => Promise<CheckBucket[] | null>,
  { fresh = false } = {},
): Promise<CheckBucket[] | null> {
  const key = keyOf(pr)
  const last = asked.get(key)
  if (!fresh && last && Date.now() - last.at < SHARED_FOR_MS) return last.answer
  const answer = read()
    .catch(() => null)
    .then((checks) => {
      const newest = asked.get(key)?.answer === answer
      // No answer is nobody's: the next one who asks tries for themselves.
      if (!checks && newest) asked.delete(key)
      if (checks && newest)
        noteChecks(pr, checks.length > 0 ? countChecks(checks) : null)
      return checks
    })
  asked.set(key, { at: Date.now(), answer })
  return answer
}

/** `source`, with the checks read once for all who ask. */
export const sharedSource = (
  source: PullRequestSource,
  options?: { fresh?: boolean },
): PullRequestSource => ({
  ...source,
  checks: (repo, number) =>
    readSharedChecks(
      { repo, number },
      () => source.checks(repo, number),
      options,
    ),
})

export interface KnownChecks {
  /** Of all pull requests that were read lately, together. */
  counts: CheckCounts
  /** How many of them that is, of how many. */
  known: number
  of: number
}

/** Null when none of them was read lately, or none has checks. */
export function knownChecks(
  prs: readonly Pick<PullRequestRef, 'repo' | 'number'>[],
): KnownChecks | null {
  const counts = { total: 0, passed: 0, failed: 0, running: 0 }
  const keys = new Set(prs.map(keyOf))
  let read = 0
  for (const key of keys) {
    const one = known.get(key)?.counts
    if (!one) continue
    read += 1
    counts.total += one.total
    counts.passed += one.passed
    counts.failed += one.failed
    counts.running += one.running
  }
  return read > 0 ? { counts, known: read, of: keys.size } : null
}

export function subscribeKnownChecks(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function resetKnownChecksForTests(): void {
  for (const { expires } of known.values()) clearTimeout(expires)
  known.clear()
  asked.clear()
}
