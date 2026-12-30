// @vitest-environment jsdom
import { publishDateTimeFormat } from '@iii-dev/console-ui/format'
import { afterEach, expect, it } from 'vitest'
import { clock, hhmm, shortDate } from '../asked'
import { brief, rangeWords, stamp, timeOf } from '../loglines'

afterEach(() => publishDateTimeFormat({}))

/** An instant at that time of the machine's own zone. */
const at = (h: number, m: number, s = 0, ms = 0) => new Date(2026, 10, 27, h, m, s, ms).toISOString()

it('writes times as before until the person chooses how', () => {
  expect(hhmm(at(0, 5))).toBe('00:05')
  expect(clock(at(14, 34))).toBe('27 Nov 14:34')
  expect(timeOf(at(7, 59, 30, 643), true)).toBe('07:59:30.643')
  expect(stamp(at(7, 59, 30))).toBe('27 Nov 07:59:30')
  expect([brief(at(7, 55)), brief(at(7, 55, 51))]).toEqual(['07:55', '07:55:51'])
})

it('writes times as the person chose in the settings of the console', () => {
  publishDateTimeFormat({ date: 'mdy', clock: '12h' })
  expect(hhmm(at(14, 34))).toBe('2:34 PM')
  expect(shortDate(at(14, 34))).toBe('Nov 27')
  expect(clock(at(14, 34))).toBe('Nov 27 2:34 PM')
  expect(timeOf(at(14, 34, 5))).toBe('2:34:05 PM')
  // Whole minutes have no seconds, whatever comes after them.
  expect(rangeWords(at(7, 0), at(14, 0))).toBe('Nov 27 7:00 AM – 2:00 PM')
})
