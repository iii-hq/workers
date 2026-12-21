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

/**
 * When the clock on the wall shows a time from `shown` to an hour later
 * (`wall`'s form): never for one that it jumps over, twice for one that comes
 * twice.
 */
export function hourSpans(clock: Clock, shown: number): { from: number; to: number }[] {
  return clock.offsets
    .map((o, i) => ({
      from: Math.max(shown - o.seconds * SECOND, i ? o.from : Number.NEGATIVE_INFINITY),
      to: Math.min(shown + HOUR - o.seconds * SECOND, clock.offsets[i + 1]?.from ?? Number.POSITIVE_INFINITY),
    }))
    .filter((span) => span.from < span.to)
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

/** `03:00`, or `03:00:20` when the seconds say something. */
export function clockTime(clock: Clock, at: number): string {
  const p = parts(clock, at)
  return p.second ? `${two(p.hour)}:${two(p.minute)}:${two(p.second)}` : `${two(p.hour)}:${two(p.minute)}`
}

/** `Sat 19`. */
export function dayText(clock: Clock, at: number): string {
  const p = parts(clock, at)
  return `${WEEKDAYS[p.weekday]} ${p.day}`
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

/** `Today at 16:00`, `Tomorrow at 03:00`, `Mon 08:00` within a week, else `24 Dec at 16:00`. */
export function whenText(clock: Clock, at: number, now: number): string {
  const days = daysAway(clock, at, now)
  const time = clockTime(clock, at)
  if (days === 0) return `Today at ${time}`
  if (days === 1) return `Tomorrow at ${time}`
  if (days === -1) return `Yesterday at ${time}`
  if (days > 1 && days < 7) return `${WEEKDAYS[parts(clock, at).weekday]} ${time}`
  return `${dateText(clock, at, now)} at ${time}`
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`

/** How long a run took: `0.2 s`, `41 s`, `1 min 12 s`, `1 h 33 min`. */
export function tookText(ms: number): string {
  if (ms < 50) return 'under 0.1 s'
  if (ms < 10 * SECOND) return `${(ms / SECOND).toFixed(1)} s`
  const seconds = Math.round(ms / SECOND)
  if (seconds < 60) return `${seconds} s`
  const minutes = Math.floor(seconds / 60)
  if (minutes < 10 && seconds % 60) return `${minutes} min ${seconds % 60} s`
  if (minutes < 60) return `${minutes} min`
  const rest = minutes % 60
  return rest ? `${Math.floor(minutes / 60)} h ${rest} min` : `${Math.floor(minutes / 60)} h`
}

/** A round length in words: `10 seconds`, `15 minutes`, `6 hours`, `2 days`; null when it is not whole in any. */
export function spanText(ms: number): string | null {
  if (ms <= 0 || ms % SECOND) return null
  if (ms % DAY === 0) return plural(ms / DAY, 'day')
  if (ms % HOUR === 0) return plural(ms / HOUR, 'hour')
  if (ms % MINUTE === 0) return plural(ms / MINUTE, 'minute')
  return plural(ms / SECOND, 'second')
}

/** `3 runs`, `1 run`. Thousands are grouped: `8,640`. */
export const count = (n: number, one: string, many = `${one}s`): string => `${grouped(n)} ${n === 1 ? one : many}`

export const grouped = (n: number): string => String(Math.round(n)).replace(/\B(?=(\d{3})+$)/g, ',')

/** `a`, `a and b`, `a, b and c`. */
export function listText(items: readonly string[]): string {
  if (items.length < 2) return items[0] ?? ''
  return `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`
}

/** What a person calls the zones whose IANA name is not how the city is written. */
const CITIES: Record<string, string> = {
  Asuncion: 'Asunción',
  Bogota: 'Bogotá',
  Belem: 'Belém',
  Cuiaba: 'Cuiabá',
  Maceio: 'Maceió',
  Merida: 'Mérida',
  Reykjavik: 'Reykjavík',
  Sao_Paulo: 'São Paulo',
  Zurich: 'Zürich',
}

/** `America/Sao_Paulo` as `São Paulo`; a name with no city in it as it is. */
export function zoneText(timezone: string): string {
  if (!timezone.includes('/') || timezone.startsWith('Etc/')) return timezone
  const last = timezone.slice(timezone.lastIndexOf('/') + 1)
  return CITIES[last] ?? last.replace(/_/g, ' ')
}
