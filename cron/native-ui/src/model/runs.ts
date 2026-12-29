/** A schedule's runs as bars: how long each took, which went wrong, which were slow, and what that says. */

import type { Tone } from '@iii-dev/native-ui'
import type { Run, Runs, Schedule, Window } from './api'
import { countIn } from './fires'
import { type Clock, HOUR, MINUTE, SECOND, tookText } from './time'
import { isBad, noteOf, stamp, wentText } from './words'

/** A bar is this many times the usual one at most: one run that hung must not flatten the others. */
const TALLEST = 5
/** Slower than this many times the usual is said, and drawn, as slow. */
const SLOW = 2

export interface Bars {
  /** Oldest first, one per bar. */
  runs: readonly Run[]
  /** Seconds; null for a fire that started no run. */
  seconds: (number | null)[]
  tones: (Tone | null)[]
  labels: string[]
  /** The top of the chart, seconds. */
  max: number
  /** How long a run that passed takes, ms; null when too few did. */
  usual: number | null
  /** How long after its time a run starts, ms. */
  late: number | null
  /** `47 of 48 passed`. */
  passed: string
}

function median(values: readonly number[]): number | null {
  if (values.length < 3) return null
  const sorted = [...values].sort((a, b) => a - b)
  return sorted[Math.floor(sorted.length / 2)]
}

export const isSlow = (run: Run, usual: number | null): boolean =>
  run.status === 'ok' &&
  usual !== null &&
  run.tookMs !== null &&
  run.tookMs > usual * SLOW &&
  run.tookMs - usual > SECOND / 2

/** The newest `n` runs of an answer (newest first) as bars. The ones still running have no length yet. */
export function barsOf(answer: Runs, n: number, clock: Clock, now: number): Bars {
  const runs = answer.runs
    .filter((r) => r.status !== 'running' && r.status !== 'sent')
    .slice(0, n)
    .reverse()
  const ok = runs.filter((r) => r.status === 'ok')
  const ran = runs.filter((r) => r.status === 'ok' || isBad(r.status))
  const usual = median(ok.flatMap((r) => r.tookMs ?? []))
  const late = median(
    ran.flatMap((r) =>
      r.late || r.scheduledAt === null || r.startedAt === null ? [] : Math.max(0, r.startedAt - r.scheduledAt),
    ),
  )
  const longest = Math.max(0, ...ran.map((r) => r.tookMs ?? 0))
  const max = Math.max(0.05, (usual ? Math.min(longest, usual * TALLEST) : longest) / SECOND)
  return {
    runs,
    // One that went wrong before it could start has no length: a stub, so it is there to see and to tap.
    seconds: runs.map((r) =>
      isBad(r.status)
        ? Math.max((r.tookMs ?? 0) / SECOND, max / 12)
        : r.status === 'ok'
          ? (r.tookMs ?? 0) / SECOND
          : null,
    ),
    tones: runs.map((r) => (isBad(r.status) ? 'danger' : isSlow(r, usual) ? 'warning' : null)),
    // The times under the bars: how each went is in its tone, and in the card under them.
    labels: runs.map((r) => stamp(clock, r.scheduledAt ?? r.startedAt ?? 0, now)),
    max,
    usual,
    late,
    passed: `${ok.length} of ${ran.length} passed`,
  }
}

/**
 * The bars in `n` slots, the empty ones first: one run is drawn as narrow as
 * one of many, where the next ones will come. `offset` is the slot of run 0.
 */
export function slotsOf(bars: Bars, n: number) {
  const offset = Math.max(0, n - bars.runs.length)
  const empty = <T>(v: T): T[] => Array.from({ length: offset }, () => v)
  return {
    offset,
    series: [...empty(null), ...bars.seconds],
    tones: [...empty(null), ...bars.tones],
    labels: [...empty(''), ...bars.labels],
  }
}

/**
 * A dense schedule's hours, oldest first: each hour from the oldest counted
 * (at most `n` back) to the one `now` is in, `counted` false for an hour the
 * log has no count of.
 */
export function hoursOf(hours: Runs['hours'], now: number, n: number) {
  const current = Math.floor(now / HOUR) * HOUR
  const by = new Map(hours.map((h) => [h.from, h]))
  const oldest = Math.max(current - (n - 1) * HOUR, Math.min(current, ...hours.map((h) => h.from)))
  if (!hours.length) return []
  const out = []
  for (let from = oldest; from <= current; from += HOUR) {
    const h = by.get(from)
    out.push({ from, counted: !!h, ok: h?.ok ?? 0, failed: h?.failed ?? 0 })
  }
  return out
}

/** The title over the bars: how many ran. */
export const lastRunsText = (n: number): string => (n === 1 ? 'LAST RUN' : n ? `LAST ${n} RUNS` : 'LAST RUNS')

/** How many runs in a row, right before `index`, each took longer than the last: a wall it was coming to. */
export function slowing(bars: Bars, index: number): number {
  let n = 0
  let after = Number.POSITIVE_INFINITY
  for (let i = index - 1; i >= 0; i--) {
    const { status, tookMs } = bars.runs[i]
    if (status !== 'ok' || tookMs === null || tookMs >= after) break
    after = tookMs
    n++
  }
  return n
}

/** What the card under the bars says of the run `index`. */
export function storyOf(bars: Bars, index: number, clock: Clock): { title: string; note: string } {
  const run = bars.runs[index]
  const title = isSlow(run, bars.usual) ? 'Passed, slower than usual' : wentText(run)
  const notes = [noteOf(run, clock)]
  if (isBad(run.status)) {
    const n = slowing(bars, index)
    if (!/[.!?…]$/.test(notes[0])) notes[0] += '.'
    if (n > 2) notes.push(`The ${n} runs before this one were each slower than the last.`)
  } else if (run.status === 'ok' && bars.usual !== null) {
    notes.push(`Usually takes ${tookText(bars.usual)}.`)
  }
  if (run.check) notes.push(`Check failed (${run.check}).`)
  return { title, note: notes.join(' ') }
}

/** `Starts about 60 ms late`. */
export function lateText(ms: number | null): string | null {
  if (ms === null) return null
  return ms < SECOND
    ? `Starts about ${Math.max(10, Math.round(ms / 10) * 10)} ms late`
    : `Starts about ${tookText(ms)} late`
}

/** Runs kept of a schedule that is followed for hours: as many as one answer brings at most. */
const MOST = 200

/** The answer after a run started, changed or ended. What was read of it stands: an event says less. */
export function withRunIn(answer: Runs, run: Run): Runs {
  const at = answer.runs.findIndex((r) => r.id === run.id)
  if (at < 0) return { ...answer, runs: [run, ...answer.runs].slice(0, MOST) }
  if (run.brief && !answer.runs[at].brief && answer.runs[at].status === run.status) return answer
  return { ...answer, runs: answer.runs.map((r, i) => (i === at ? run : r)) }
}

// ── A schedule that fires every few seconds ─────────────────────────────────

/** Bars of the live row: a minute each. */
export const LIVE_MINUTES = 24

/**
 * How many times it started in each of the last minutes, the last one still
 * going. They are the ground: muted, the minute now in the ink, a minute with
 * a failure in danger.
 */
export function liveBars(
  s: Schedule,
  window: Window,
  now: number,
): { at: number; counts: number[]; tones: (Tone | null)[] } {
  const f = window.fires.get(s.id)
  const at = Math.floor(now / MINUTE) * MINUTE
  const counts: number[] = []
  const tones: (Tone | null)[] = []
  for (let i = LIVE_MINUTES - 1; i >= 0; i--) {
    const from = at - i * MINUTE
    counts.push(countIn(f, Math.max(from, s.since), Math.min(from + MINUTE, now + 1)))
    const bad = f?.marks.some((m) => isBad(m.status) && m.at >= from && m.at < from + MINUTE)
    tones.push(bad ? 'danger' : i === 0 ? null : 'muted')
  }
  return { at, counts, tones }
}
