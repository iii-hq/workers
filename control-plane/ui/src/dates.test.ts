// @vitest-environment jsdom
import { publishDateTimeFormat } from '@iii-dev/console-ui/format'
import { afterEach, expect, it } from 'vitest'
import { sinceText } from './cloud-answer'
import { hhmm, monthDay } from './dates'
import { asOf } from './first'

afterEach(() => publishDateTimeFormat({}))

const at = (day: number, h: number, m: number) => new Date(2026, 11, day, h, m).getTime()

it('writes times as before until the person chooses how', () => {
  expect([hhmm(at(12, 0, 5)), hhmm(at(12, 14, 2))]).toEqual(['00:05', '14:02'])
  expect([monthDay(at(12, 9, 0)), monthDay(at(12, 9, 0), true)]).toEqual(['Dec 12', 'Dec 12, 2026'])
  expect(asOf(at(12, 14, 2), at(12, 15, 0))).toBe('As of 14:02')
  expect(asOf(at(12, 14, 2), at(13, 15, 0))).toBe('As of Dec 12, 14:02')
})

it('writes times as the person chose in the settings of the console', () => {
  publishDateTimeFormat({ date: 'dmy', clock: '12h' })
  expect(hhmm(at(12, 14, 2))).toBe('2:02 PM')
  expect(asOf(at(12, 14, 2), at(13, 15, 0))).toBe('As of 12 Dec, 2:02 PM')
  expect(sinceText(at(12, 9, 0), at(13, 15, 0))).toBe('yesterday at 9:00 AM')
})
