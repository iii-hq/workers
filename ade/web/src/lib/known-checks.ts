/**
 * The checks of pull requests as this page last read them, by pull request.
 * One pull request shows in several places (the Context panel, a link in a
 * message): one of them reads, all of them say the same.
 */
import type { PullRequestRef, PullRequestSource } from './chat-aside'
import { githubPullRequest, isFinished, type LinkedItem } from './linked-items'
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
/** What was read last, however long ago; null: no checks then. */
const lastRead = new Map<string, { counts: CheckCounts | null; at: number }>()
/** The numbers that came with each link last, and when they changed. The first
    ones can be from any time, so they count as old. */
const said = new Map<string, { numbers: string; at: number }>()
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
  lastRead.set(key, { counts, at: Date.now() })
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
  const keys = new Set(prs.map(keyOf))
  return together([...keys].map((key) => known.get(key)?.counts))
}

function together(
  all: readonly (CheckCounts | undefined)[],
): KnownChecks | null {
  const counts = { total: 0, passed: 0, failed: 0, running: 0 }
  const read = all.filter((one) => one !== undefined)
  for (const one of read) {
    counts.total += one.total
    counts.passed += one.passed
    counts.failed += one.failed
    counts.running += one.running
  }
  return read.length > 0 ? { counts, known: read.length, of: all.length } : null
}

/** The checks of linked items: some are only what somebody read last. */
export interface ItemChecks extends KnownChecks {
  /** How many of those running this page saw itself lately. */
  runningNow: number
  /** Whether all of it is from an earlier reading, or a part. */
  last?: 'all' | 'some'
}

/** Today's harness doesn't say when it read an item. It does so after a turn,
    so once the numbers change they are newer than what this page read before. */
function changedAt({ id, linkedAtMs, checks }: LinkedItem): number {
  // Two chats can have the same pull request, each with numbers of its own.
  const link = `${id} ${linkedAtMs ?? ''}`
  const numbers = JSON.stringify(checks ?? null)
  const last = said.get(link)
  if (last?.numbers === numbers) return last.at
  const at = last ? Date.now() : 0
  said.set(link, { numbers, at })
  return at
}

/**
 * The checks of linked items that are still open, all together, whatever
 * service they are on. What this page read counts for a while, and then the
 * newer one of that and of what the item's own service said; null when nobody
 * knows of any.
 */
export function itemChecks(items: readonly LinkedItem[]): ItemChecks | null {
  const open = new Map(
    items.filter((item) => !isFinished(item)).map((item) => [item.id, item]),
  )
  let runningNow = 0
  let now = 0
  const all = [...open.values()].map((item) => {
    const pr = githubPullRequest(item)
    const saidAt = item.readAtMs ?? changedAt(item)
    const seen = pr ? known.get(keyOf(pr))?.counts : undefined
    if (seen) {
      now += 1
      runningNow += seen.running
      return seen
    }
    const read = pr ? lastRead.get(keyOf(pr)) : undefined
    return read && read.at >= saidAt ? (read.counts ?? undefined) : item.checks
  })
  const sum = together(all)
  if (!sum) return null
  const last = now === sum.known ? undefined : now > 0 ? 'some' : 'all'
  return { ...sum, runningNow, last }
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
  lastRead.clear()
  said.clear()
  asked.clear()
}
