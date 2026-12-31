import { useEffect, useLayoutEffect, useRef } from 'react'
import { type PullRequestRow, pullRequestKey } from '@/lib/chat-aside'
import {
  type CheckBucket,
  type CheckCounts,
  countChecks,
} from '@/lib/pull-request-checks'
import { type EventSource, pullRequestEvents } from '@/lib/pull-request-events'

/** How often running checks are read again: one `gh` call per pull request. */
export const LIVE_CHECKS_MS = 20_000
/** Every how many rounds (two minutes) checks that ended, or never came, are
    looked at: a push starts new ones, a merge can end the pull request. */
export const SLOW_ROUND = 6
/** How many rounds a pull request's checks are read before that slows down:
    they start a while after a push, and one that fails at once ends before
    the others have started. */
const FIRST_ROUNDS = { none: SLOW_ROUND, ended: 2 }
/** How many reads in a row may go unanswered (offline, signed out, GitHub's
    limit) before a count is old: it is then read at the slow pace too. */
export const MISSED_READS = 3
/** A push brings an event for every check that starts and ends. So a pull
    request is read this long after the last one, and while they keep coming
    this long after the first. */
export const AFTER_EVENTS_MS = 2_500
export const EVENTS_MAX_MS = 10_000

const NONE: ReadonlyMap<string, EventSource> = new Map()

/** A chat's tab in the background is `visibility: hidden`, a closed drawer
    `display: none`; both keep what is in them mounted. */
export function onScreen(element: HTMLElement | null): boolean {
  if (!element || document.visibilityState === 'hidden') return false
  if (getComputedStyle(element).visibility === 'hidden') return false
  return element.checkVisibility?.() !== false
}

/** What reading again brought, by pull request. Null: it has no checks. `old`:
    nobody answers, so what is shown is only the last known. */
export type LiveCounts = Readonly<Record<string, CheckCounts | null | 'old'>>

/**
 * Reads the checks of the open pull requests again while they are on screen:
 * running ones every 20 seconds, others at first and then every two minutes.
 * One in `watched` is read when GitHub's event says that it changed, and on
 * the timer only at first and every two minutes, while its events come.
 * `onCounts` gets what was answered; a read that failed is left out until
 * `MISSED_READS` of them in a row make the count `old`.
 */
export function useLiveChecks({
  rows,
  since,
  watched = NONE,
  ...callbacks
}: {
  rows: readonly PullRequestRow[]
  /** The ones whose event may be observed, by `pullRequestKey`. */
  watched?: ReadonlyMap<string, EventSource>
  /** Changes when there may be a new push: the first rounds start over. */
  since: string
  /** Null while checks cannot be read; answers null when it failed. `fresh`:
      an event says that something changed, so no answer from before will do. */
  read:
    | ((
        pr: PullRequestRow,
        options: { fresh: boolean },
      ) => Promise<CheckBucket[] | null>)
    | null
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
  const latest = useRef({ open, watched, ...callbacks })
  useLayoutEffect(() => {
    latest.current = { open, watched, ...callbacks }
  })
  const on = callbacks.read !== null && open.length > 0
  const observable = open
    .map(pullRequestKey)
    .filter((key) => watched.has(key))
    .map((key) => `${key} ${watched.get(key)?.namespace}`)
    .join()
  /** Outlives the effects: two reads never run at once. */
  const reading = useRef(false)
  const reader = useRef<{
    follow: () => void
    start: () => () => void
  } | null>(null)

  useEffect(() => {
    if (!on) return
    let alive = true
    let rounds = 0
    let away = false
    const missed = new Map<string, number>()
    /** Rounds since a pull request came into the list. */
    const listed = new Map<string, number>()
    /** The counts the last read here brought, as text: only the numbers
        matter. */
    const brought = new Map<string, string>()
    /** The ones an event came for since they were last read. */
    const told = new Set<string>()
    let over = false
    let toldAt = 0
    let timer: number | undefined

    // Out of sight it would only use up the person's GitHub limit.
    const inSight = () => onScreen(latest.current.shown())

    const look = async (
      due: readonly PullRequestRow[],
      { slow = false } = {},
    ) => {
      const { read } = latest.current
      if (!read || due.length === 0) return
      // Also when a round comes first: the event is answered by this read.
      const fresh = new Set(
        due.filter((row) => told.delete(pullRequestKey(row))),
      )
      reading.current = true
      const answers = await Promise.all(
        due.map((row) =>
          read(row, { fresh: fresh.has(row) }).catch(() => null),
        ),
      )
      reading.current = false
      if (!alive) return
      const got: Record<string, CheckCounts | null | 'old'> = {}
      let settled = false
      due.forEach((row, index) => {
        // Not when a full read replaced the row meanwhile, or it isn't open.
        const stands = latest.current.open.includes(row)
        const checks = answers[index]
        const key = pullRequestKey(row)
        if (!checks) {
          const misses = (missed.get(key) ?? 0) + 1
          missed.set(key, misses)
          if (stands && misses >= MISSED_READS) got[key] = 'old'
          return
        }
        missed.delete(key)
        const next = checks.length > 0 ? countChecks(checks) : null
        brought.set(key, JSON.stringify(next))
        if (!stands) return
        got[key] = next
        const ended = row.counts?.running && !next?.running
        if (ended || (slow && row.autoMerge)) settled = true
      })
      latest.current.onCounts(got)
      if (settled) latest.current.onSettled()
    }

    const lookAtTold = () => {
      if (reading.current) {
        timer = window.setTimeout(lookAtTold, AFTER_EVENTS_MS)
        return
      }
      toldAt = 0
      const due = latest.current.open.filter((row) =>
        told.has(pullRequestKey(row)),
      )
      // Observed again when back in sight, and read then.
      const seen = inSight()
      if (seen && !over) void look(due)
      else if (seen) latest.current.onSettled()
      told.clear()
      if (!seen) return follow()
      over = false
    }
    const tell = (key: string) => {
      told.add(key)
      toldAt ||= Date.now()
      window.clearTimeout(timer)
      const latestAt = toldAt + EVENTS_MAX_MS - Date.now()
      timer = window.setTimeout(
        lookAtTold,
        Math.max(0, Math.min(AFTER_EVENTS_MS, latestAt)),
      )
    }
    const events = pullRequestEvents({
      onEvent: (key, ended) => {
        over ||= ended
        tell(key)
      },
      onLive: tell,
    })
    /** Events carry every check, so out of sight nobody observes them. */
    const follow = () => {
      const { open, watched } = latest.current
      const wanted = new Map<string, EventSource & { pr: PullRequestRow }>()
      for (const pr of inSight() ? open : []) {
        const key = pullRequestKey(pr)
        const source = watched.get(key)
        if (source) wanted.set(key, { pr, ...source })
      }
      events.follow(wanted)
    }

    /** A full read can begin before a read here and end after it: then the row
        holds the older counts. */
    const overwritten = (key: string, counts: CheckCounts | null) => {
      const last = brought.get(key)
      return last !== undefined && last !== JSON.stringify(counts)
    }

    const round = () => {
      follow()
      if (reading.current) return
      if (!inSight()) {
        away = true
        return
      }
      // What was read before may be old by now: all of them start over.
      if (away) listed.clear()
      away = false
      rounds += 1
      const slow = rounds % SLOW_ROUND === 0
      const due = latest.current.open.filter((row) => {
        const { counts, checksOld } = row
        const key = pullRequestKey(row)
        const age = (listed.get(key) ?? 0) + 1
        listed.set(key, age)
        const misses = missed.get(key) ?? 0
        const soon = events.tells(key)
          ? (misses > 0 && misses < MISSED_READS) || overwritten(key, counts)
          : counts && counts.running > 0
        if (soon && !checksOld) return true
        const first = counts ? FIRST_ROUNDS.ended : FIRST_ROUNDS.none
        return slow || age <= first
      })
      void look(due, { slow })
    }

    reader.current = {
      follow,
      start: () => {
        rounds = 0
        missed.clear()
        listed.clear()
        const every = window.setInterval(round, LIVE_CHECKS_MS)
        return () => window.clearInterval(every)
      },
    }
    document.addEventListener('visibilitychange', follow)
    return () => {
      alive = false
      reader.current = null
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', follow)
      events.follow(new Map())
    }
  }, [on])

  // biome-ignore lint/correctness/useExhaustiveDependencies: `since` starts the first rounds over
  useEffect(() => reader.current?.start(), [on, since])

  // biome-ignore lint/correctness/useExhaustiveDependencies: `observable` stands for the rows and `watched`
  useEffect(() => reader.current?.follow(), [on, observable])
}
