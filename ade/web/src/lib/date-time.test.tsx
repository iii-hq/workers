// @vitest-environment jsdom
import {
  formatDateTime,
  parseDateTime,
  publishDateTimeFormat,
} from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import { formatReplyClock } from './turn-summary'

const example = new Date(2026, 11, 23, 14, 46, 7, 123)
const short = { time: { timeStyle: 'short' } } as const

afterEach(() => publishDateTimeFormat(null))

describe('console date and clock', () => {
  it.each([
    ['dmy-dot', '23.12.2026'],
    ['dmy', '23/12/2026'],
    ['mdy', '12/23/2026'],
    ['ymd', '2026-12-23'],
  ])('writes %s independently of the browser', (date, expected) => {
    publishDateTimeFormat({ date, clock: '24h' })
    expect(formatDateTime(example, short)).toBe(`${expected} 14:46`)
    expect(formatDateTime(example, { time: false })).toBe(expected)
    expect(formatDateTime(example, { date: false })).toBe('14:46:07')
  })

  it.each([
    ['dmy-dot', '23 Dec', '23.12'],
    ['dmy', '23 Dec', '23/12'],
    ['mdy', 'Dec 23', '12/23'],
    ['ymd', 'Dec 23', '12-23'],
  ])('keeps partial dates short with %s', (date, named, numeric) => {
    publishDateTimeFormat({ date, clock: '24h' })
    expect(
      formatDateTime(example, {
        date: { day: 'numeric', month: 'short' },
        time: false,
      }),
    ).toBe(named)
    expect(
      formatDateTime(example, {
        date: { day: '2-digit', month: '2-digit' },
        time: false,
      }),
    ).toBe(numeric)
    expect(formatReplyClock(+example, +example + 86400000)).toBe(
      `${named}, 14:46`,
    )
    expect(
      formatDateTime(example, {
        date: { weekday: 'short' },
        time: { timeStyle: 'short' },
      }),
    ).toBe('Wed 14:46')
    expect(
      formatDateTime(example, {
        date: { month: 'long' },
      }),
    ).toBe('December')
  })

  it('keeps explicit fields in the requested zone and date styles numeric', () => {
    publishDateTimeFormat({ date: 'dmy-dot', clock: '24h' })
    const date = '2026-11-30T23:05:00Z'
    const timeZone = 'Europe/Zurich'
    expect(
      formatDateTime(date, {
        date: { day: 'numeric', month: 'short', weekday: 'short' },
        time: false,
        timeZone,
      }),
    ).toBe('Tue 1 Dec')
    expect(
      formatDateTime(date, {
        date: { dateStyle: 'short' },
        time: false,
        timeZone,
      }),
    ).toBe('01.12.2026')
  })

  it('keeps System and invalid fields on the original formatting path', () => {
    publishDateTimeFormat({ date: 'unrecognized', clock: 24 })
    expect(formatDateTime(example)).toBe(example.toLocaleString())
    expect(formatReplyClock(+example, +example)).toBe('2:46 PM')
    expect(parseDateTime({ date: 'ymd', clock: null })).toEqual({
      date: 'ymd',
      clock: 'system',
    })
    expect(formatDateTime('not a date')).toBe('')
  })

  it('respects midnight, zone, subsecond precision and independent choices', () => {
    const date = '2026-12-22T23:05:07.123Z'
    const timeZone = 'Europe/Zurich'
    publishDateTimeFormat({ date: 'dmy-dot' })
    expect(formatDateTime(date, { timeZone, time: false })).toBe('23.12.2026')
    expect(formatReplyClock(+example, +example)).toBe('2:46 PM')
    publishDateTimeFormat({ clock: '24h' })
    expect(
      formatDateTime(date, {
        timeZone,
        date: false,
        time: { fractionalSecondDigits: 3 },
      }),
    ).toBe('00:05:07.123')
    expect(formatReplyClock(+example, +example + 86400000)).toBe(
      'Dec 23, 14:46',
    )
    publishDateTimeFormat({ clock: '12h' })
    expect(formatDateTime(date, { ...short, timeZone, date: false })).toBe(
      '12:05 AM',
    )
    expect(formatDateTime(example, { ...short, date: false })).toBe('2:46 PM')
  })

  it('reuses a log clock without carrying its zone or precision into other labels', () => {
    const stamp = '2026-12-23T14:46:07.123Z'
    const options = {
      date: false,
      timeZone: 'UTC',
      time: { fractionalSecondDigits: 3 },
    } as const
    publishDateTimeFormat({ clock: '12h' })
    expect(formatDateTime(stamp, options)).toBe('2:46:07.123 PM')
    expect(formatDateTime(Date.parse(stamp) + 1, options)).toBe(
      '2:46:07.124 PM',
    )
    expect(
      formatDateTime(stamp, { ...options, timeZone: 'Europe/Zurich' }),
    ).toBe('3:46:07.123 PM')
    expect(formatDateTime(stamp, { ...options, ...short })).toBe('2:46 PM')
    publishDateTimeFormat({ clock: '24h' })
    expect(formatDateTime(stamp, options)).toBe('14:46:07.123')
  })

  it('renders on a host without a publisher and updates an already mounted page', () => {
    const host = document.createElement('div')
    const root = createRoot(host)
    function WorkerPage() {
      const prefs = useDateTimeFormat()
      return <span>{formatDateTime(example, {}, prefs)}</span>
    }
    act(() => root.render(<WorkerPage />))
    try {
      expect(host.textContent).toBe(example.toLocaleString())
      act(() => publishDateTimeFormat({ date: 'dmy-dot', clock: '24h' }))
      expect(host.textContent).toBe('23.12.2026 14:46:07')
      act(() => publishDateTimeFormat({}))
      expect(host.textContent).toBe(example.toLocaleString())
    } finally {
      act(() => root.unmount())
    }
  })
})
