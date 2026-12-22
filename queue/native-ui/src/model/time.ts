/**
 * Clock and lengths of time for a VM with neither `Intl` nor a timezone
 * database. The worker sends the offsets of the person's timezone with every
 * overview (`Clock`); from them an instant becomes a time on that clock.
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

const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'] as const
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'] as const

const two = (n: number): string => String(n).padStart(2, '0')

/** What the clock on the wall shows at `at`, as if it were UTC: read it with `Date`'s UTC methods. */
function wall(clock: Clock, at: number): Date {
  let seconds = clock.offsets[0]?.seconds ?? 0
  for (const o of clock.offsets) {
    if (o.from > at) break
    seconds = o.seconds
  }
  return new Date(at + seconds * SECOND)
}

/** `14:38`, or `14:38:05` with its seconds. */
export function clockTime(clock: Clock, at: number, seconds = false): string {
  const d = wall(clock, at)
  const time = `${two(d.getUTCHours())}:${two(d.getUTCMinutes())}`
  return seconds ? `${time}:${two(d.getUTCSeconds())}` : time
}

/** How many midnights lie between `now` and `at`: 0 today, 1 tomorrow, -1 yesterday. */
export function daysAway(clock: Clock, at: number, now: number): number {
  const day = (t: number) => Math.floor(wall(clock, t).getTime() / DAY)
  return day(at) - day(now)
}

/** `yesterday`, `Wed` within a week, else `2 Dec`; null today. For beside a row's time, which has no day. */
export function dayText(clock: Clock, at: number, now: number): string | null {
  const days = daysAway(clock, at, now)
  if (days === 0) return null
  if (days === -1) return 'yesterday'
  if (days === 1) return 'tomorrow'
  const d = wall(clock, at)
  if (Math.abs(days) < 7) return WEEKDAYS[d.getUTCDay()]
  const year = d.getUTCFullYear() === wall(clock, now).getUTCFullYear() ? '' : ` ${d.getUTCFullYear()}`
  return `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}${year}`
}

/** `14:38` today, `yesterday 14:38`, `Wed 14:38` within a week, else `2 Dec 14:38`: after since, at or from. */
export function whenText(clock: Clock, at: number, now: number, seconds = false): string {
  return [dayText(clock, at, now), clockTime(clock, at, seconds)].filter(Boolean).join(' ')
}

/** `Sent at 11:30`, `Sent yesterday at 11:30`, `Sent Wed 11:30`: a moment in a sentence, after its verb. */
export function onText(clock: Clock, at: number, now: number, seconds = false): string {
  const days = daysAway(clock, at, now)
  const time = clockTime(clock, at, seconds)
  if (days === 0) return `at ${time}`
  if (days === -1) return `yesterday at ${time}`
  return `on ${whenText(clock, at, now, seconds)}`
}

export const plural = (n: number, one: string, many = `${one}s`): string => (Math.round(n) === 1 ? one : many)

/** Thousands are grouped: `8,640`. */
export const grouped = (n: number): string => String(Math.round(n)).replace(/\B(?=(\d{3})+$)/g, ',')

/** `3 messages`, `1 message`. */
export const count = (n: number, one: string, many?: string): string => `${grouped(n)} ${plural(n, one, many)}`

/** `a`, `a and b`, `a, b and c`. */
export function listText(items: readonly string[]): string {
  if (items.length < 2) return items[0] ?? ''
  return `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`
}

/** A length of time as people say it: `10 s`, `2 min 30 s`, `15 min`, `1 h 20 min`, `2 days`. */
export function spanText(ms: number): string {
  const seconds = Math.round(ms / SECOND)
  if (ms > 0 && ms < SECOND) return `${Math.round(ms)} ms`
  if (seconds < 60) return `${seconds} s`
  const minutes = Math.floor(seconds / 60)
  if (minutes < 10 && seconds % 60) return `${minutes} min ${seconds % 60} s`
  if (seconds < HOUR / SECOND) return `${Math.round(seconds / 60)} min`
  const hours = Math.floor(seconds / 3600)
  const rest = Math.round((seconds % 3600) / 60)
  if (hours < 48) return rest && rest < 60 ? `${hours} h ${rest} min` : `${rest === 60 ? hours + 1 : hours} h`
  return `${Math.round(hours / 24)} days`
}

/** A wait that is a guess from the pace: `less than a minute`, `about 9 min`. */
export function aboutText(ms: number): string {
  if (ms < MINUTE) return 'less than a minute'
  return `about ${spanText(ms < HOUR ? Math.round(ms / MINUTE) * MINUTE : Math.round(ms / (5 * MINUTE)) * 5 * MINUTE)}`
}
