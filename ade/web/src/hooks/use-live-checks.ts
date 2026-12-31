import { useEffect, useLayoutEffect, useRef } from 'react'
import { type PullRequestRow, pullRequestKey } from '@/lib/chat-aside'
import { isBlockedForNoReason } from '@/lib/pull-request-button'
import {
  type CheckBucket,
  type CheckCounts,
  countChecks,
} from '@/lib/pull-request-checks'

/** How often running checks are read again: one `gh` call per pull request. */
export const LIVE_CHECKS_MS = 20_000
/** Every how many rounds (two minutes) checks that ended, or never came, are
    looked at: a push starts new ones, a merge can end the pull request. */
export const SLOW_ROUND = 6
/** A rule that stays unmet is asked about this often, not for ever. */
const LOOKS_AGAIN = 3
/** How many rounds a pull request's checks are read before that slows down:
    they start a while after a push, and one that fails at once ends before
    the others have started. */
const FIRST_ROUNDS = { none: SLOW_ROUND, ended: 2 }
/** How many reads in a row may go unanswered (offline, signed out, GitHub's
    limit) before a count is old: it is then read at the slow pace too. */
export const MISSED_READS = 3

/** A chat's tab in the background is `visibility: hidden`, a closed drawer
    `display: none`; both keep what is in them mounted. */
function onScreen(element: HTMLElement | null): boolean {
  if (!element) return false
  if (getComputedStyle(element).visibility === 'hidden') return false
  return element.checkVisibility?.() !== false
}

/** What reading again brought, by pull request. Null: it has no checks. `old`:
    nobody answers, so what is shown is only the last known. */
export type LiveCounts = Readonly<Record<string, CheckCounts | null | 'old'>>

/**
 * Reads the checks of the open pull requests again while they are on screen:
 * running ones every 20 seconds, others at first and then every two minutes.
 * `onCounts` gets what was answered; a read that failed is left out until
 * `MISSED_READS` of them in a row make the count `old`.
 */
export function useLiveChecks({
  rows,
  since,
  ...callbacks
}: {
  rows: readonly PullRequestRow[]
  /** Changes when there may be a new push: the first rounds start over. */
  since: string
  /** Null while checks cannot be read; answers null when it failed. */
  read: ((pr: PullRequestRow) => Promise<CheckBucket[] | null>) | null
  onCounts: (counts: LiveCounts) => void
  /** A pull request may have changed by itself: its running checks ended, or
      it waits for GitHub to merge it. */
  onSettled: () => void
  /** Where the pull requests are drawn, if they are. */
  shown: () => HTMLElement | null
}): void {
  const open = rows.filter(
    (row) => row.state === 'open' || row.state === 'draft',
  )
  const latest = useRef({ open, ...callbacks })
  useLayoutEffect(() => {
    latest.current = { open, ...callbacks }
  })
  const on = callbacks.read !== null && open.length > 0

  // biome-ignore lint/correctness/useExhaustiveDependencies: `since` starts the first rounds over
  useEffect(() => {
    if (!on) return
    let alive = true
    let reading = false
    let rounds = 0
    const missed = new Map<string, number>()
    /** How often a commit that is blocked for no reason was looked at again. */
    const looked = new Map<string, number>()
    const mayBeFree = (row: PullRequestRow, checks: CheckCounts | null) => {
      if (row.state !== 'open' || !row.merge || !checks) return false
      if (checks.running > 0 || checks.failed > 0) return false
      const times = looked.get(row.merge.head) ?? 0
      if (!isBlockedForNoReason(row.merge) || times >= LOOKS_AGAIN) return false
      looked.set(row.merge.head, times + 1)
      return true
    }
    /** Rounds since a pull request came into the list. */
    const listed = new Map<string, number>()
    const round = async () => {
      const { open, read, shown } = latest.current
      if (reading || !read) return
      // Out of sight it would only use up the person's GitHub limit.
      if (document.visibilityState === 'hidden' || !onScreen(shown())) return
      rounds += 1
      const slow = rounds % SLOW_ROUND === 0
      const due = open.filter((row) => {
        const { counts, checksOld } = row
        const key = pullRequestKey(row)
        const age = (listed.get(key) ?? 0) + 1
        listed.set(key, age)
        if (counts && counts.running > 0 && !checksOld) return true
        const first = counts ? FIRST_ROUNDS.ended : FIRST_ROUNDS.none
        return slow || age <= first
      })
      if (due.length === 0) return
      reading = true
      const answers = await Promise.all(
        due.map((row) => read(row).catch(() => null)),
      )
      reading = false
      if (!alive) return
      const got: Record<string, CheckCounts | null | 'old'> = {}
      let settled = false
      due.forEach((row, index) => {
        // A full read brought a newer row meanwhile, or it isn't open any more.
        if (!latest.current.open.includes(row)) return
        const checks = answers[index]
        const key = pullRequestKey(row)
        if (!checks) {
          const misses = (missed.get(key) ?? 0) + 1
          missed.set(key, misses)
          if (misses >= MISSED_READS) got[key] = 'old'
          return
        }
        missed.delete(key)
        const next = checks.length > 0 ? countChecks(checks) : null
        got[key] = next
        const ended = row.counts?.running && !next?.running
        if (ended || (slow && (row.autoMerge || mayBeFree(row, next))))
          settled = true
      })
      latest.current.onCounts(got)
      if (settled) latest.current.onSettled()
    }
    const timer = window.setInterval(() => void round(), LIVE_CHECKS_MS)
    return () => {
      alive = false
      window.clearInterval(timer)
    }
  }, [on, since])
}
