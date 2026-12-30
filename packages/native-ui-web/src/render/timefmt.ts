/**
 * Timestamp's text: a moment (epoch ms) in one of the catalogue's time
 * styles, formatted with Intl in the person's locale, relative to `now`.
 * Pure (now is a parameter) so the tests pin it; the component redraws on
 * the schedule `refreshDelay` gives.
 */

import { zoneOf } from './time-axis'

export type TimeStyle = 'relative' | 'short' | 'elapsed' | 'date' | 'time' | 'dateTime'

const SECOND = 1000
const MINUTE = 60 * SECOND
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

const cache = new Map<string, Intl.DateTimeFormat | Intl.RelativeTimeFormat | Intl.NumberFormat>()

/** A locale Intl takes: the one given when valid, else en-US. */
function usable(locale: string): string {
  try {
    return Intl.getCanonicalLocales(locale)[0] ?? 'en-US'
  } catch {
    return 'en-US'
  }
}

function dateFormat(locale: string, options: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const key = `d|${locale}|${JSON.stringify(options)}`
  let f = cache.get(key) as Intl.DateTimeFormat | undefined
  if (!f) {
    f = new Intl.DateTimeFormat(usable(locale), options)
    cache.set(key, f)
  }
  return f
}

function relativeFormat(locale: string, style: 'long' | 'narrow'): Intl.RelativeTimeFormat {
  const key = `r|${locale}|${style}`
  let f = cache.get(key) as Intl.RelativeTimeFormat | undefined
  if (!f) {
    f = new Intl.RelativeTimeFormat(usable(locale), { numeric: 'auto', style })
    cache.set(key, f)
  }
  return f
}

function unitFormat(locale: string, unit: 'minute' | 'hour' | 'day'): Intl.NumberFormat {
  const key = `n|${locale}|${unit}`
  let f = cache.get(key) as Intl.NumberFormat | undefined
  if (!f) {
    f = new Intl.NumberFormat(usable(locale), { style: 'unit', unit, unitDisplay: 'narrow' })
    cache.set(key, f)
  }
  return f
}

/** Local midnight of a moment. */
function dayStart(ms: number): number {
  const d = new Date(ms)
  d.setHours(0, 0, 0, 0)
  return d.getTime()
}

/** The date: abbreviated month and day, the year only when it is not this year (`now`'s). */
function dateText(at: number, now: number, locale: string, withTime: boolean): string {
  const sameYear = new Date(at).getFullYear() === new Date(now).getFullYear()
  const options: Intl.DateTimeFormatOptions = { month: 'short', day: 'numeric' }
  if (!sameYear) options.year = 'numeric'
  if (withTime) {
    options.hour = 'numeric'
    options.minute = '2-digit'
  }
  return dateFormat(locale, options).format(at)
}

function clock(totalSeconds: number): string {
  const h = Math.floor(totalSeconds / 3600)
  const m = Math.floor((totalSeconds % 3600) / 60)
  const s = totalSeconds % 60
  const ss = String(s).padStart(2, '0')
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`
}

/** `at` in `style`, seen at `now`, in `locale`. */
export function formatTime(at: number, style: TimeStyle, now: number, locale: string): string {
  const delta = at - now
  const abs = Math.abs(delta)
  const sign = delta < 0 ? -1 : 1
  switch (style) {
    case 'relative': {
      const rtf = relativeFormat(locale, 'long')
      if (abs < 45 * SECOND) return rtf.format(0, 'second')
      if (abs < 45 * MINUTE) return rtf.format(sign * Math.max(1, Math.round(abs / MINUTE)), 'minute')
      if (abs < 22 * HOUR) return rtf.format(sign * Math.max(1, Math.round(abs / HOUR)), 'hour')
      if (abs < 7 * DAY) {
        const days = Math.round(Math.abs(dayStart(at) - dayStart(now)) / DAY)
        return rtf.format(sign * Math.max(1, days), 'day')
      }
      return dateText(at, now, locale, false)
    }
    case 'short': {
      if (abs < 45 * SECOND) return relativeFormat(locale, 'long').format(0, 'second')
      if (abs >= 7 * DAY) return dateText(at, now, locale, false)
      let text: string
      if (abs < HOUR) text = unitFormat(locale, 'minute').format(Math.max(1, Math.floor(abs / MINUTE)))
      else if (abs < DAY) text = unitFormat(locale, 'hour').format(Math.floor(abs / HOUR))
      else text = unitFormat(locale, 'day').format(Math.floor(abs / DAY))
      return delta > 0 ? `in ${text}` : text
    }
    case 'elapsed':
      return clock(Math.floor(abs / SECOND))
    case 'date':
      return dateText(at, now, locale, false)
    case 'time':
      return dateFormat(locale, { hour: 'numeric', minute: '2-digit' }).format(at)
    case 'dateTime':
      return dateText(at, now, locale, true)
    default:
      return dateText(at, now, locale, false)
  }
}

/** A time of day, in the zone it is given (the browser's own when it knows no such zone). */
export function clockText(at: number, locale: string, zone?: string | null): string {
  const options: Intl.DateTimeFormatOptions = { hour: 'numeric', minute: '2-digit' }
  return dateFormat(locale, { ...options, timeZone: zoneOf(zone) }).format(at)
}

/** The full date and time (a Timestamp's tooltip and what a screen reader says). */
export function fullTime(at: number, locale: string): string {
  return dateFormat(locale, { dateStyle: 'full', timeStyle: 'short' }).format(at)
}

/**
 * How long until the text can change: elapsed at the next whole second, relative and short every
 * minute (every 10 s in the first minute); null for the fixed styles.
 */
export function refreshDelay(at: number, style: TimeStyle, now: number): number | null {
  switch (style) {
    case 'elapsed': {
      const into = Math.abs(now - at) % SECOND
      return now >= at ? SECOND - into : into || SECOND
    }
    case 'relative':
    case 'short':
      return Math.abs(now - at) < MINUTE ? 10 * SECOND : MINUTE
    default:
      return null
  }
}
