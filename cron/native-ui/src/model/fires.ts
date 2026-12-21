/** Questions about the fires of a window: how many, which is next, what starts in the same second. */

import {
  type Fires,
  type Listing,
  markOfRun,
  type Run,
  type RunEvent,
  type Schedule,
  type Skip,
  type Window,
} from './api'
import { isBad, isDense, isFrequent, isUntold, nameOf } from './words'

/** The fires of a band's stretch inside `from` (included) to `to` (not): how many, and the first. */
function inBand(span: { from: number; to: number }, every: number, from: number, to: number): [number, number | null] {
  const first = span.from + Math.max(0, Math.ceil((from - span.from) / every)) * every
  const last = Math.min(span.to, to - 1)
  return first > last ? [0, null] : [Math.floor((last - first) / every) + 1, first]
}

/** How many times it fires from `from` (included) to `to` (not). */
export function countIn(f: Fires | undefined, from: number, to: number): number {
  if (!f) return 0
  if (!f.band) return f.at.reduce((n, at) => (at >= from && at < to ? n + 1 : n), 0)
  const { everyMs, spans } = f.band
  return spans.reduce((n, span) => n + inBand(span, everyMs, from, to)[0], 0)
}

/** The first fire from `from` (included) to `to` (not). */
export function firstIn(f: Fires | undefined, from: number, to: number): number | null {
  if (!f) return null
  if (!f.band) return f.at.find((at) => at >= from && at < to) ?? null
  for (const span of f.band.spans) {
    const at = inBand(span, f.band.everyMs, from, to)[1]
    if (at !== null) return at
  }
  return null
}

/**
 * Its next fire after `now`. The worker's answer says it until that moment
 * passes; from then on a constant interval goes on by itself and the others
 * look in the window. null: none to come, or only a new answer can tell.
 */
export function nextOf(s: Schedule, f: Fires | undefined, now: number): number | null {
  if (!s.enabled || s.nextAt === null) return null
  // It had the last of its runs since the answer.
  if (s.saved?.maxFires && s.saved.fired >= s.saved.maxFires) return null
  if (s.nextAt > now) return s.nextAt
  if (s.cadence.kind === 'every' && !s.filtered) {
    const { everyMs, phaseMs } = s.cadence
    const at = phaseMs + (Math.floor((now - phaseMs) / everyMs) + 1) * everyMs
    return s.endsAt !== null && at >= s.endsAt ? null : at
  }
  return f && !f.band ? (f.at.find((at) => at > now) ?? null) : null
}

/** The fire somebody asked to skip, until its time comes. `nextOf` is after it. */
export const skipOf = (s: Schedule, now: number): Skip | null => {
  const skip = s.enabled ? s.saved?.skip : null
  return skip && skip.at > now ? skip : null
}

/** Whether only the worker can say when it fires next: its next fire came and `nextOf` finds none. */
export const isSpent = (s: Schedule, f: Fires | undefined, now: number): boolean =>
  s.enabled && s.nextAt !== null && s.nextAt <= now && nextOf(s, f, now) === null

/**
 * The instants at which two or more schedules start, in order. "Together"
 * is the same second, not an overlap. A schedule that fires every hour or
 * more often does not count: it would start with everything.
 */
export function togetherIn(
  schedules: readonly Schedule[],
  fires: ReadonlyMap<string, Fires>,
  from: number,
  to: number,
): { at: number; schedules: Schedule[] }[] {
  const byInstant = new Map<number, Schedule[]>()
  for (const s of schedules) {
    if (isFrequent(s)) continue
    for (const at of fires.get(s.id)?.at ?? []) {
      if (at < from || at >= to) continue
      const here = byInstant.get(at)
      if (here) here.push(s)
      else byInstant.set(at, [s])
    }
  }
  return [...byInstant]
    .filter(([, all]) => all.length > 1)
    .map(([at, all]) => ({ at, schedules: rarestFirst(all) }))
    .sort((a, b) => a.at - b.at)
}

/** The one that happens least often is the news; the others come after it, by name. */
export const rarestFirst = (schedules: readonly Schedule[]): Schedule[] =>
  [...schedules].sort((a, b) => a.perDay - b.perDay || (nameOf(a) < nameOf(b) ? -1 : 1))

/** When a run belongs on a time axis: its scheduled time, or when it was asked for. */
export const momentOf = (run: Run): number => run.scheduledAt ?? run.startedAt ?? 0

/**
 * `schedule` after what a `cron::on-run` event says, or itself. What was read
 * of it may be from after the event: what it knows already is not counted
 * twice. One runs at a time.
 */
export function withRun(schedule: Schedule, event: RunEvent): Schedule {
  const { saved } = schedule
  if (!saved || schedule.id !== event.scheduleId) return schedule
  const { run } = event
  if (saved.last?.id === run.id) return schedule
  const ran = run.startedAt !== null
  if (run.status === 'running') {
    if (saved.running) return schedule
    // A run by hand is not one of its fires.
    const fired = saved.fired + (run.scheduledAt === null ? 0 : 1)
    return { ...schedule, fires: schedule.fires + 1, saved: { ...saved, fired, running: 1 } }
  }
  // One that fails every few seconds keeps the reason that was read until the next is.
  const error = isDense(schedule) && isUntold(run) && saved.last && isBad(saved.last.status) ? saved.last.error : null
  return {
    ...schedule,
    failed: schedule.failed + (isBad(run.status) ? 1 : 0),
    dropped: schedule.dropped + (ran ? 0 : run.count),
    saved: {
      ...saved,
      // The last one that ran: a fire that started nothing says nothing about how it goes.
      last: ran ? (error ? { ...run, error } : run) : saved.last,
      lastFailed: isBad(run.status) ? (error ? { ...run, error } : run) : saved.lastFailed,
      skip: run.onRequest ? null : saved.skip,
      running: ran ? 0 : saved.running,
    },
  }
}

/**
 * The listing that was `read`, after the events `heard` since it was asked
 * for: it may be from before any of them. `known` is the one on screen.
 */
export function withHeard(read: Listing, heard: readonly RunEvent[], known: Listing | null): Listing {
  if (!heard.length) return read
  const ran = heard.filter((e) => e.run.startedAt !== null)
  const had = new Map(known?.schedules.map((s) => [s.id, s]))
  const schedules = read.schedules.map((s) => {
    // Nothing tells which of the fires that started none the answer counted, and they only add up.
    const dropped = Math.max(s.dropped, had.get(s.id)?.dropped ?? 0)
    const until = ran.map((e) => e.run.id).lastIndexOf(s.saved?.last?.id ?? '')
    const after = ran.slice(until + 1).reduce(withRun, s)
    return dropped === after.dropped ? after : { ...after, dropped }
  })
  return { ...read, schedules }
}

/** The schedule with what was read of its last run and its last failure, unless a later one ended meanwhile. */
export function withReason(schedule: Schedule, read: Schedule['saved'] | undefined): Schedule {
  const { saved } = schedule
  if (!saved || !read) return schedule
  const newer = (had: Run | null, got: Run | null) => (had?.brief && got && momentOf(got) >= momentOf(had) ? got : had)
  const last = newer(saved.last, read.last)
  const lastFailed = newer(saved.lastFailed, read.lastFailed)
  if (last === saved.last && lastFailed === saved.lastFailed) return schedule
  return { ...schedule, saved: { ...saved, last, lastFailed } }
}

/** The window after the event: a mark appears, changes, or goes when the run ended well. */
export function withMark(window: Window, event: RunEvent): Window {
  const row = window.fires.get(event.scheduleId)
  const at = momentOf(event.run)
  if (!row || at < window.from || at >= window.to) return window
  const marks = row.marks.filter((m) => m.id !== event.run.id)
  if (event.run.status !== 'ok') marks.push(markOfRun(event.run, at))
  const fires = new Map(window.fires)
  fires.set(event.scheduleId, { ...row, marks })
  return { ...window, fires }
}
