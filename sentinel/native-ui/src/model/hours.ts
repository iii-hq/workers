/** When the errors came: the hours of a day, the days of a month, whether they still come and how often. */

import type { Activity, Hours, Problem } from './api'
import {
  type Clock,
  clockTime,
  count as counted,
  dateText,
  daysAway,
  HOUR,
  instant,
  MINUTE,
  midnight,
  parts,
  SECOND,
  two,
  WEEKDAY_NAMES,
  wall,
} from './time'

const NONE: Hours = { problemId: '', hours: [], times: [] }

export const hoursOf = (activity: Activity | null, id: string): Hours => activity?.byProblem.get(id) ?? NONE

/** The errors of `[from, to)`. Counted from the moments when they are all here, else by whole hours. */
export function between(h: Hours, from: number, to: number): number {
  if (h.times) {
    let n = 0
    for (const t of h.times) if (t >= from && t < to) n++
    return n
  }
  let n = 0
  for (const hour of h.hours) if (hour.at >= from && hour.at < to) n += hour.count
  return n
}

/** The errors of `many` stretches of `step`, one after the other from `from`: in one pass, however many there are. */
export function spread(h: Hours, from: number, step: number, many: number): number[] {
  const all = new Array<number>(many).fill(0)
  const add = (at: number, n: number) => {
    const i = Math.floor((at - from) / step)
    if (i >= 0 && i < many) all[i] += n
  }
  if (h.times) for (const t of h.times) add(t, 1)
  else for (const hour of h.hours) add(hour.at, hour.count)
  return all
}

// ── Still going ─────────────────────────────────────────────────────────────

/** The latest errors that came one after the other. */
export interface Stretch {
  since: number
  last: number
  count: number
  /** The usual wait between two, ms; null for a single one. */
  every: number | null
  /** The moment of each was read: whether it goes on can be told. */
  known: boolean
}

/** Past this without an error, one stretch ended and the next is another. */
const APART = HOUR

export function stretchOf(h: Hours, p: Problem): Stretch {
  const times = h.times
  if (!times?.length) return { since: p.last, last: p.last, count: 1, every: null, known: false }
  let i = times.length - 1
  while (i > 0 && times[i] - times[i - 1] <= APART) i--
  const [since, last, count] = [times[i], times[times.length - 1], times.length - i]
  return { since, last, count, every: count > 1 && last > since ? (last - since) / (count - 1) : null, known: true }
}

/**
 * Until when an error is still expected, at its pace: past it, it is quiet.
 * One error is not something that goes on, nor are two: the second may be a
 * try again.
 */
export function goingUntil(s: Stretch): number | null {
  if (s.count < 3) return null
  return s.last + Math.min(HOUR, Math.max(10 * MINUTE, 3 * (s.every ?? 0)))
}

export const isGoing = (s: Stretch, now: number): boolean => (goingUntil(s) ?? 0) > now

/**
 * From when on it went quiet, without another error. One or two say no pace:
 * they are quiet after ten minutes; with the moments unread, after an hour.
 */
export const calmFrom = (s: Stretch): number => (s.known ? (goingUntil(s) ?? s.last + 10 * MINUTE) : s.last + HOUR)

export const hasStopped = (s: Stretch, now: number): boolean => now >= calmFrom(s)

/** `one every 9 min`, `4 a minute`, `8 in 10 s`; null for one that says nothing. */
export function paceText(s: Stretch): string | null {
  if (s.every === null) return null
  // Less than a minute of them is not a pace by the minute.
  if (s.last - s.since < MINUTE) return `${s.count} in ${Math.max(1, Math.round((s.last - s.since) / SECOND))} s`
  if (s.every >= 1.5 * MINUTE) return `one every ${Math.round(s.every / MINUTE)} min`
  if (s.every >= 30 * SECOND) return 'one a minute'
  return `${Math.round(MINUTE / Math.max(1, s.every))} a minute`
}

/**
 * The usual wait between two errors: now, for one that is going on; else over
 * its whole life. null when there is nothing to say it by.
 */
export function waitOf(p: Problem, s: Stretch, now: number): number | null {
  if (isGoing(s, now) && s.every) return s.every
  if (p.count < 2 || p.last <= p.first) return null
  return (p.last - p.first) / (p.count - 1)
}

// ── The last 24 hours ───────────────────────────────────────────────────────

export interface Slot {
  from: number
  to: number
  /** Its hour on the wall: `11:00`. */
  label: string
}

/** The hours on the clock up to the one of `now`, the oldest first. */
export function lastHours(clock: Clock, now: number, many = 24): Slot[] {
  const shown = wall(clock, now)
  const top = instant(clock, shown - (((shown % HOUR) + HOUR) % HOUR))
  return Array.from({ length: many }, (_, i) => {
    const from = top - (many - 1 - i) * HOUR
    return { from, to: from + HOUR, label: clockTime(clock, from) }
  })
}

/** `11:00 to 12:00`. */
export const slotText = (clock: Clock, slot: Slot): string =>
  `${clockTime(clock, slot.from)} to ${clockTime(clock, slot.to)}`

// ── The days of a problem ───────────────────────────────────────────────────

export interface Heat {
  rows: string[]
  columns: string[]
  cells: { r: number; c: number; level: number; label: string }[]
  /** The cell of the latest error. */
  latest: [number, number]
  /** What a cell says when it is picked. */
  tell: (r: number, c: number) => { title: string; errors: string; text: string }
}

const ROWS = 7
/** The fewest hours drawn. */
const COLUMNS = 6

interface Day {
  start: number
  /** Errors by hour of the day. */
  hours: number[]
  /** The first and the last of each hour that had any. */
  within: Map<number, { first: number; last: number }>
  first: number
  last: number
  /** Whether first and last are to the minute. */
  exact: boolean
}

/** The days of what was read: several lines of one problem ask for them. */
const reckoned = new WeakMap<Hours, { clock: Clock; days: Day[] }>()

function daysOf(h: Hours, clock: Clock): readonly Day[] {
  const known = reckoned.get(h)
  if (known?.clock === clock) return known.days
  const days = reckon(h, clock)
  reckoned.set(h, { clock, days })
  return days
}

function reckon(h: Hours, clock: Clock): Day[] {
  const days = new Map<number, Day>()
  const add = (at: number, n: number, until: number, exact: boolean) => {
    const start = midnight(clock, at)
    const day = days.get(start) ?? {
      start,
      hours: new Array<number>(24).fill(0),
      within: new Map(),
      first: at,
      last: until,
      exact,
    }
    const { hour } = parts(clock, at)
    day.hours[hour] += n
    const own = day.within.get(hour) ?? { first: at, last: until }
    day.within.set(hour, { first: Math.min(own.first, at), last: Math.max(own.last, until) })
    day.first = Math.min(day.first, at)
    day.last = Math.max(day.last, until)
    days.set(start, day)
  }
  if (h.times) for (const t of h.times) add(t, 1, t, true)
  else for (const hour of h.hours) add(hour.at, hour.count, hour.at + HOUR, false)
  return [...days.values()].sort((a, b) => a.start - b.start)
}

/** Minutes since midnight, on the wall. */
const minuteOf = (clock: Clock, at: number) => {
  const p = parts(clock, at)
  return p.hour * 60 + p.minute
}

const spanText = (clock: Clock, of: { first: number; last: number }) => {
  const [a, b] = [clockTime(clock, of.first).slice(0, 5), clockTime(clock, of.last).slice(0, 5)]
  return a === b ? `At ${a}` : `${a} to ${b}`
}

/** Whether two days had it at about the same time of day. */
function sameHours(clock: Clock, a: Day, b: Day): boolean {
  const [f1, l1, f2, l2] = [a.first, a.last, b.first, b.last].map((t) => minuteOf(clock, t))
  return f1 <= l2 + 60 && f2 <= l1 + 60 && Math.abs(f1 - f2) <= 90 && Math.abs(l1 - l2) <= 90
}

/** What a heat map is told of its problem, besides its hours. */
export interface Known {
  going: boolean
  /** It is known that it stopped by itself: an open one, read without a break since. */
  stopped: boolean
  /** Its first error ever; null when that is not among what was asked. */
  first: number | null
  /** From when on an hour without errors is known to have had none; absent where none is asked about. */
  from?: number
}

/** The days that had errors by hour, the last ones; null when there are none. */
export function heatOf(h: Hours, clock: Clock, now: number, known: Known, least = COLUMNS): Heat | null {
  const { going } = known
  const all = daysOf(h, clock)
  if (!all.length) return null
  const days = all.slice(-ROWS)
  const used = Array.from({ length: 24 }, (_, i) => i).filter((i) => days.some((d) => d.hours[i]))
  let [first, last] = [used[0], used[used.length - 1]]
  // Around them, so that it is seen where they stop.
  if (last - first + 1 < least) {
    const before = Math.max(1, Math.floor((least - (last - first + 1)) / 2) - 1)
    last = Math.min(23, Math.max(0, first - before) + least - 1)
    first = last - least + 1
  }
  const most = Math.max(...days.flatMap((d) => d.hours))
  const name = (d: Day) => (daysAway(clock, d.start, now) === 0 ? 'Today' : dateText(clock, d.start, now))
  const cells = days.flatMap((d, r) =>
    d.hours.flatMap((n, hour) =>
      n && hour >= first && hour <= last
        ? [
            {
              r,
              c: hour - first,
              level: 0.22 + (0.78 * n) / most,
              label: `${name(d)}, ${two(hour)}:00, ${counted(n, 'error')}`,
            },
          ]
        : [],
    ),
  )
  const newest = days[days.length - 1]
  const lastHour = minuteOf(clock, newest.exact ? newest.last : newest.last - 1) / 60
  const busiest = newest.hours.indexOf(Math.max(...newest.hours))
  return {
    rows: days.map(name),
    columns: Array.from({ length: last - first + 1 }, (_, i) => two(first + i)),
    cells,
    latest: [days.length - 1, (going ? Math.floor(lastHour) : busiest) - first],
    tell: (r, c) => {
      const d = days[r]
      const hour = first + c
      const n = d?.hours[hour] ?? 0
      const title = d ? `${name(d)}, ${two(hour)}:00` : ''
      if (!d || !n) {
        // Of an hour in which nobody says it was read, only that none is known.
        const read = !!d && d.start + hour * HOUR >= (known.from ?? Number.POSITIVE_INFINITY)
        return {
          title,
          errors: read ? 'No errors' : 'None known',
          text: always(clock, all) ?? (read ? 'Nothing came in this hour.' : 'None is known of this hour.'),
        }
      }
      const before = all.find((x) => daysAway(clock, x.start, d.start) === -7)
      const same = before && sameHours(clock, before, d)
      const weekday = WEEKDAY_NAMES[parts(clock, d.start).weekday]
      const today = daysAway(clock, d.start, now) === 0
      const then = today ? `last ${weekday}` : `the ${weekday} before`
      const on = going && d === newest && today
      const born = known.first !== null && daysAway(clock, known.first, d.start) === 0
      const own = d.within.get(hour)
      // The card is of one hour: what is of the whole day says so.
      const span =
        n === d.hours.reduce((a, b) => a + b, 0)
          ? `${born ? 'The first time: ' : ''}${spanText(clock, d)}`
          : `${own && d.exact ? `${spanText(clock, own)}. ` : ''}${born ? 'The first day, from' : today ? 'Today from' : 'That day from'} ${spanText(clock, d)}`
      return {
        title,
        errors: counted(n, 'error'),
        text: [
          `${span}${same ? `, the same hours as ${then}` : ''}.`,
          on
            ? 'It is still going.'
            : known.stopped && d === newest
              ? `It stopped by itself${same ? ' again' : ''}.`
              : '',
        ]
          .filter(Boolean)
          .join(' '),
      }
    },
  }
}

/** `It only comes between 10:45 and 11:30, on Fridays.`; null when it has no such habit. */
export function always(clock: Clock, days: readonly Day[]): string | null {
  if (days.length < 2) return null
  const from = Math.min(...days.map((d) => minuteOf(clock, d.first)))
  const to = Math.max(...days.map((d) => minuteOf(clock, d.last)))
  if (to - from > 6 * 60 || days.some((d) => d.last - d.first > 6 * HOUR)) return null
  const hm = (m: number) => `${two(Math.floor(m / 60))}:${two(m % 60)}`
  const weekdays = new Set(days.map((d) => parts(clock, d.start).weekday))
  const [only] = weekdays
  const on = weekdays.size === 1 ? `, on ${WEEKDAY_NAMES[only]}s` : ''
  return from === to ? `It only comes at ${hm(from)}${on}.` : `It only comes between ${hm(from)} and ${hm(to)}${on}.`
}

export const habitOf = (h: Hours, clock: Clock): string | null => always(clock, daysOf(h, clock))

/** Whether today it came at the hours it came a week ago. */
export function likeLastWeek(h: Hours, clock: Clock, now: number): string | null {
  const days = daysOf(h, clock)
  const today = days.find((d) => daysAway(clock, d.start, now) === 0)
  const before = days.find((d) => daysAway(clock, d.start, now) === -7)
  if (!today || !before || !sameHours(clock, today, before)) return null
  return `as last ${WEEKDAY_NAMES[parts(clock, now).weekday]}`
}

/** `1 a night`, `3 a day`: how often it comes, for one that comes most days. null for another. */
export function dailyOf(h: Hours, clock: Clock, now: number): string | null {
  const days = daysOf(h, clock)
  if (days.length < 3) return null
  const span = daysAway(clock, days[days.length - 1].start, days[0].start) + 1
  if (days.length < span * 0.7 || daysAway(clock, days[days.length - 1].start, now) < -2) return null
  const each = Math.round(days.reduce((n, d) => n + d.hours.reduce((a, b) => a + b, 0), 0) / days.length)
  const night = days.every((d) => d.hours.every((n, hour) => !n || hour < 6))
  return `${each} a ${night ? 'night' : 'day'}`
}

/** The start of the day `days` before the one of `now`. */
export const daysBack = (clock: Clock, now: number, days: number): number => midnight(clock, now, -days)
