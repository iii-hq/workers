/**
 * Calendar and clock for a VM with neither `Intl` nor a timezone database.
 * The worker sends the offsets of the person's timezone with its answers
 * (`Clock`); from them an instant becomes a time on that clock. From a worker
 * that sends none, only how long ago it was can be said.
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

const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'] as const
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'] as const

const two = (n: number): string => String(n).padStart(2, '0')

/** What the clock on the wall shows at `at`, as if it were UTC: read it with `Date`'s UTC methods. */
function wall(clock: Clock, at: number): number {
  let seconds = clock.offsets[0]?.seconds ?? 0
  for (const o of clock.offsets) {
    if (o.from > at) break
    seconds = o.seconds
  }
  return at + seconds * SECOND
}

const shown = (clock: Clock, at: number): Date => new Date(wall(clock, at))

/** `14:12`. */
export function clockTime(clock: Clock, at: number): string {
  const d = shown(clock, at)
  return `${two(d.getUTCHours())}:${two(d.getUTCMinutes())}`
}

const weekday = (d: Date): string => WEEKDAYS[(d.getUTCDay() + 6) % 7]

/** `4 Dec`, with the year when it is not the one of `now`. */
function dateText(clock: Clock, at: number, now: number): string {
  const d = shown(clock, at)
  const year = d.getUTCFullYear() === shown(clock, now).getUTCFullYear() ? '' : ` ${d.getUTCFullYear()}`
  return `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}${year}`
}

/** How many midnights lie between `now` and `at`: 0 today, -1 yesterday. */
function daysAway(clock: Clock, at: number, now: number): number {
  const day = (t: number) => Math.floor(wall(clock, t) / DAY)
  return day(at) - day(now)
}

/** Without a clock: `now`, `5 min ago`, `3 h ago`, `12 days ago`, `4 months ago`. */
function agoText(at: number, now: number): string {
  const ms = Math.max(0, now - at)
  if (ms < MINUTE) return 'now'
  if (ms < HOUR) return `${Math.floor(ms / MINUTE)} min ago`
  if (ms < DAY) return `${Math.floor(ms / HOUR)} h ago`
  const days = Math.floor(ms / DAY)
  if (days < 60) return days === 1 ? '1 day ago' : `${days} days ago`
  return `${Math.floor(days / 30)} months ago`
}

/** In a row of a list: `14:12` today, `Wed` within the week, else `4 Dec`. */
export function whenText(clock: Clock | null, at: number, now: number): string {
  if (!clock) return agoText(at, now)
  const days = daysAway(clock, at, now)
  if (days >= 0) return clockTime(clock, at)
  return days > -7 ? weekday(shown(clock, at)) : dateText(clock, at, now)
}

/** Of a round: `Today, 14:31`, `Mon 14 Dec, 10:02`. */
export function momentText(clock: Clock | null, at: number, now: number): string {
  if (!clock) return agoText(at, now)
  const time = clockTime(clock, at)
  const days = daysAway(clock, at, now)
  if (days >= 0) return `Today, ${time}`
  return days === -1 ? `Yesterday, ${time}` : `${weekday(shown(clock, at))} ${dateText(clock, at, now)}, ${time}`
}

/** The part of the calendar something belongs to, on the person's clock when there is one. */
export function ageOf(clock: Clock | null, at: number, now: number): 0 | 1 | 2 {
  const days = clock ? -daysAway(clock, at, now) : Math.floor(Math.max(0, now - at) / DAY)
  return days <= 0 ? 0 : days < 7 ? 1 : 2
}
export const AGES = ['Today', 'This week', 'Earlier'] as const
/** The same without a clock: a day is then 24 hours. */
export const AGES_AGO = ['Last 24 hours', 'Last 7 days', 'Earlier'] as const
