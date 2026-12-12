import { describe, expect, it } from 'vitest'
import { formatTime, fullTime, refreshDelay } from '../src/render/timefmt'

// A fixed now, in local time so the calendar checks hold in any time zone.
const NOW = new Date(2026, 10, 27, 15, 30, 0).getTime()
const SEC = 1000
const MIN = 60 * SEC
const HOUR = 60 * MIN
const DAY = 24 * HOUR
const en = (at: number, style: Parameters<typeof formatTime>[1]) => formatTime(at, style, NOW, 'en-US')

describe('relative', () => {
  it('says now under 45 seconds, either way', () => {
    expect(en(NOW, 'relative')).toBe('now')
    expect(en(NOW - 44 * SEC, 'relative')).toBe('now')
    expect(en(NOW + 30 * SEC, 'relative')).toBe('now')
  })

  it('counts minutes, hours and days', () => {
    expect(en(NOW - 50 * SEC, 'relative')).toBe('1 minute ago')
    expect(en(NOW - 5 * MIN, 'relative')).toBe('5 minutes ago')
    expect(en(NOW + 5 * MIN, 'relative')).toBe('in 5 minutes')
    expect(en(NOW - 3 * HOUR, 'relative')).toBe('3 hours ago')
    expect(en(NOW + 2 * HOUR, 'relative')).toBe('in 2 hours')
    expect(en(NOW - 23 * HOUR, 'relative')).toBe('yesterday')
    expect(en(NOW + 24 * HOUR, 'relative')).toBe('tomorrow')
    expect(en(NOW - 3 * DAY, 'relative')).toBe('3 days ago')
  })

  it('gives the date past a week', () => {
    expect(en(new Date(2026, 10, 10, 9, 0).getTime(), 'relative')).toBe('Nov 10')
    expect(en(new Date(2025, 2, 14, 12, 0).getTime(), 'relative')).toBe('Mar 14, 2025')
  })

  it('speaks the locale', () => {
    expect(formatTime(NOW - 5 * MIN, 'relative', NOW, 'pt-BR')).toBe('há 5 minutos')
    expect(formatTime(NOW - 23 * HOUR, 'relative', NOW, 'pt-BR')).toBe('ontem')
  })

  it('falls back to en-US for a locale Intl rejects', () => {
    expect(formatTime(NOW - 5 * MIN, 'relative', NOW, 'not a locale!')).toBe('5 minutes ago')
  })
})

describe('short', () => {
  it('abbreviates', () => {
    expect(en(NOW - 10 * SEC, 'short')).toBe('now')
    expect(en(NOW - 5 * MIN, 'short')).toBe('5m')
    expect(en(NOW - 50 * SEC, 'short')).toBe('1m')
    expect(en(NOW - 3 * HOUR, 'short')).toBe('3h')
    expect(en(NOW - 2 * DAY, 'short')).toBe('2d')
    expect(en(NOW + 5 * MIN, 'short')).toBe('in 5m')
    expect(en(NOW - 8 * DAY, 'short')).toBe('Nov 19')
  })
})

describe('elapsed', () => {
  it('runs as m:ss, then h:mm:ss', () => {
    expect(en(NOW - 42 * SEC, 'elapsed')).toBe('0:42')
    expect(en(NOW - (4 * MIN + 5 * SEC), 'elapsed')).toBe('4:05')
    expect(en(NOW - (HOUR + 2 * MIN + 33 * SEC), 'elapsed')).toBe('1:02:33')
    expect(en(NOW + 90 * SEC, 'elapsed')).toBe('1:30')
  })
})

describe('date and time', () => {
  const thisYear = new Date(2026, 2, 14, 15, 4).getTime()
  const lastYear = new Date(2025, 2, 14, 15, 4).getTime()

  it('drops the year when it is this year', () => {
    expect(en(thisYear, 'date')).toBe('Mar 14')
    expect(en(lastYear, 'date')).toBe('Mar 14, 2025')
  })

  it('gives the time per locale', () => {
    expect(en(thisYear, 'time')).toBe('3:04 PM')
    expect(formatTime(thisYear, 'time', NOW, 'de-DE')).toBe('15:04')
  })

  it('gives the date then the time', () => {
    expect(en(thisYear, 'dateTime')).toBe('Mar 14, 3:04 PM')
    expect(en(lastYear, 'dateTime')).toBe('Mar 14, 2025, 3:04 PM')
  })

  it('gives the full moment for the tooltip', () => {
    expect(fullTime(thisYear, 'en-US')).toBe('Saturday, March 14, 2026 at 3:04 PM')
  })
})

describe('refresh', () => {
  it('ticks elapsed on the second, relative by the minute', () => {
    expect(refreshDelay(NOW - 1500, 'elapsed', NOW)).toBe(500)
    expect(refreshDelay(NOW - 2000, 'elapsed', NOW)).toBe(1000)
    expect(refreshDelay(NOW - 20 * SEC, 'relative', NOW)).toBe(10 * SEC)
    expect(refreshDelay(NOW - 5 * MIN, 'short', NOW)).toBe(MIN)
    expect(refreshDelay(NOW, 'date', NOW)).toBeNull()
  })
})
