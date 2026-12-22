/**
 * Calendar and clock for a VM with neither `Intl` nor a timezone database.
 * The worker sends the offsets of the person's timezone with every answer
 * (`Clock`); from them an instant becomes a date on that clock and back,
 * with its daylight saving. Nothing here knows a timezone by name.
 */

export const SECOND = 1000
export const MINUTE = 60 * SECOND
export const HOUR = 60 * MINUTE
export const DAY = 24 * HOUR

/** A timezone's clock: from each instant on, it is `seconds` ahead of UTC. In order, the first covering what comes before it. */
export interface Clock {
  timezone: string
  /** The worker's present when it answered, epoch ms. */
  now: number
  offsets: readonly { from: number; seconds: number }[]
}

export const UTC: Clock = { timezone: 'UTC', now: 0, offsets: [{ from: 0, seconds: 0 }] }

/** Monday first, as the app counts weekdays: 0 is Monday. */
export const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'] as const
export const WEEKDAY_NAMES = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'] as const
export const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'] as const
export const MONTH_NAMES = [
  'January',
  'February',
  'March',
  'April',
  'May',
  'June',
  'July',
  'August',
  'September',
  'October',
  'November',
  'December',
] as const

export const two = (n: number): string => String(n).padStart(2, '0')

/** What the clock on the wall shows at `at`, as if it were UTC: read it with `Date`'s UTC methods. */
export function wall(clock: Clock, at: number): number {
  let seconds = clock.offsets[0]?.seconds ?? 0
  for (const o of clock.offsets) {
    if (o.from > at) break
    seconds = o.seconds
  }
  return at + seconds * SECOND
}

/**
 * When the clock on the wall shows `shown` (`wall`'s form). Of a time that
 * comes twice, the first; of one that the clock jumps over, as much later as
 * the jump, which is what the worker does with them.
 */
export function instant(clock: Clock, shown: number): number {
  const { offsets } = clock
  for (let i = 0; i < offsets.length; i++) {
    const at = shown - offsets[i].seconds * SECOND
    const until = offsets[i + 1]?.from ?? Number.POSITIVE_INFINITY
    // Before this stretch begins: the jump went over it. The offset before the jump says when.
    if (i > 0 && at < offsets[i].from) return shown - offsets[i - 1].seconds * SECOND
    if (at < until) return at
  }
  return shown
}

export interface Parts {
  year: number
  /** 1 to 12. */
  month: number
  day: number
  hour: number
  minute: number
  second: number
  /** 0 is Monday. */
  weekday: number
}

/** A `wall` time's fields. */
export function fields(shown: number): Parts {
  const d = new Date(shown)
  return {
    year: d.getUTCFullYear(),
    month: d.getUTCMonth() + 1,
    day: d.getUTCDate(),
    hour: d.getUTCHours(),
    minute: d.getUTCMinutes(),
    second: d.getUTCSeconds(),
    weekday: (d.getUTCDay() + 6) % 7,
  }
}

export const parts = (clock: Clock, at: number): Parts => fields(wall(clock, at))

/** The midnight `days` after the one that began the day of `at`. */
export function midnight(clock: Clock, at: number, days = 0): number {
  const shown = wall(clock, at)
  return instant(clock, shown - (((shown % DAY) + DAY) % DAY) + days * DAY)
}

/** `11:52`. */
export function clockTime(clock: Clock, at: number): string {
  const p = parts(clock, at)
  return `${two(p.hour)}:${two(p.minute)}`
}

/** `18 Dec`, with the year when it is not the one of `now`. */
export function dateText(clock: Clock, at: number, now: number = clock.now): string {
  const p = parts(clock, at)
  const year = p.year === parts(clock, now).year ? '' : ` ${p.year}`
  return `${p.day} ${MONTHS[p.month - 1]}${year}`
}

/** How many midnights lie between `now` and `at`: 0 today, 1 tomorrow, -1 yesterday. */
export function daysAway(clock: Clock, at: number, now: number): number {
  const day = (t: number) => Math.floor(wall(clock, t) / DAY)
  return day(at) - day(now)
}

/** `3 memories`, `1 memory`. Thousands are grouped: `8,640`. */
export const count = (n: number, one: string, many = `${one}s`): string => `${grouped(n)} ${n === 1 ? one : many}`

export const grouped = (n: number): string => String(Math.round(n)).replace(/\B(?=(\d{3})+$)/g, ',')

/** `a`, `a and b`, `a, b and c`. */
export function listText(items: readonly string[]): string {
  if (items.length < 2) return items[0] ?? ''
  return `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`
}
