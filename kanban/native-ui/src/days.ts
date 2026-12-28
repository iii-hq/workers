/**
 * Days as the person counts them. The script has no calendar of its own (no
 * `Intl`), so the worker says how far the zone is from UTC and since when.
 * Pure: no `iii`.
 */

const DAY = 86_400_000
const MINUTE = 60_000
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
export const WEEKDAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']

/** A day, counted from Jan 1 1970. */
export type Day = number

export interface Calendar {
  /** The day an instant falls on. */
  day(at: number): Day
  /** The day that begins at `at`, and the one that ends there: an hour more or less doesn't change them. */
  startsAt(at: number): Day
  endsAt(at: number): Day
  /** The instant a day begins. */
  starts(day: Day): number
  /** The time of day of an instant: `09:12`. */
  time(at: number): string
}

/** Since when (epoch ms) a zone is that many minutes east of UTC, the oldest first. */
export type Offsets = readonly (readonly [from: number, minutes: number])[]

export function calendar(offsets: Offsets): Calendar {
  const east = (at: number) => {
    let minutes = offsets[0]?.[1] ?? 0
    for (const [from, now] of offsets) if (from <= at) minutes = now
    return minutes * MINUTE
  }
  const day = (at: number) => Math.floor((at + east(at)) / DAY)
  const starts = (d: Day) => {
    const at = d * DAY - east(d * DAY - east(d * DAY))
    if (day(at) >= d) return at
    // Its midnight is one that the clocks skip: it begins when they are put forward.
    const skips = offsets.find(([from]) => day(from) === d && day(from - 1) < d)
    return skips ? skips[0] : at
  }
  const two = (n: number) => String(n).padStart(2, '0')
  const time = (at: number) => {
    const minutes = Math.floor((at + east(at)) / MINUTE) % (24 * 60)
    return `${two(Math.floor(minutes / 60))}:${two(minutes % 60)}`
  }
  return { time, day, startsAt: (at) => day(at + DAY / 2), endsAt: (at) => day(at - DAY / 2), starts }
}

/** `offsets` as a worker gives them, or null when it gives none (one older than them). */
export function offsetsOf(v: unknown): Offsets | null {
  if (!Array.isArray(v)) return null
  const all = v.filter(
    (o): o is [number, number] =>
      Array.isArray(o) && Number.isFinite(o[0]) && Number.isFinite(o[1]) && Math.abs(o[1]) <= 24 * 60,
  )
  return all.length ? all.sort((a, b) => a[0] - b[0]) : null
}

/**
 * How far the zone is from UTC, from an instant that begins a day (or the last one of the day before): right for
 * every zone up to 12 hours away.
 */
export function guessed(midnight: number | null): Offsets {
  if (midnight === null) return [[0, 0]]
  const at = (midnight + 1) % MINUTE === 0 ? midnight + 1 : midnight
  return [[0, Math.round((Math.round(at / DAY) * DAY - at) / MINUTE)]]
}

/** `2026-12-20` as a day; anything else is null. */
export function dayOf(date: string | null | undefined): Day | null {
  const m = date?.match(/^(\d{4})-(\d{2})-(\d{2})/)
  const at = m ? Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])) : Number.NaN
  return Number.isNaN(at) ? null : Math.floor(at / DAY)
}

/** A day as `2026-12-20`. */
export const isoOf = (day: Day): string => new Date(day * DAY).toISOString().slice(0, 10)

/** `Dec 20`; the year too when it isn't about now. */
export function dateOf(day: Day, today: Day): string {
  const d = new Date(day * DAY)
  const words = `${MONTHS[d.getUTCMonth()]} ${d.getUTCDate()}`
  return Math.abs(day - today) > 300 ? `${words}, ${d.getUTCFullYear()}` : words
}

export const monthOf = (day: Day): string => MONTHS[new Date(day * DAY).getUTCMonth()]
/** The first day of its month. */
export const isFirst = (day: Day): boolean => new Date(day * DAY).getUTCDate() === 1
/** 0 is Monday. (Jan 1 1970 was a Thursday.) */
export const weekdayOf = (day: Day): number => (((day + 3) % 7) + 7) % 7

/** `today`, `Friday` within the week, else the date. */
export function nearOf(day: Day, today: Day): string {
  const off = day - today
  if (off === 0) return 'today'
  if (off === 1) return 'tomorrow'
  if (off === -1) return 'yesterday'
  return off > 0 && off < 7 ? WEEKDAYS[weekdayOf(day)] : dateOf(day, today)
}
