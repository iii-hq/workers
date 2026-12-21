/** A schedule as a sentence: form to expression, and back. The table is the worker's too (cron/src/describe.rs). */
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { type Cadence, readCadence } from '../src/model/api'
import {
  dateWord,
  expressionOf,
  type Form,
  INTERVALS,
  moved,
  sentenceOf,
  turnInto,
  whenOf,
} from '../src/model/sentence'
import { type Clock, HOUR, MINUTE, SECOND } from '../src/model/time'
import { at, NOW } from './data'

const table = JSON.parse(readFileSync(new URL('../../tests/fixtures/sentences.json', import.meta.url), 'utf8')) as {
  now: number
  cases: { form: Form; timezone: string; expression: string; description: unknown }[]
}
const clock: Clock = { timezone: 'America/Sao_Paulo', now: table.now, offsets: [{ from: 0, seconds: -10800 }] }
const words = (form: Form, timezone = 'America/Sao_Paulo') =>
  sentenceOf(form, timezone, 2026)
    .map((p) => (typeof p === 'string' ? p : `[${p.text}]`))
    .join(' ')
const days = (d: number[], ...times: string[]): Form => ({ kind: 'days', days: d, times })
const ALL = [0, 1, 2, 3, 4, 5, 6]

describe('the table both sides check', () => {
  it('covers every kind', () => {
    expect(new Set(table.cases.map((c) => c.form.kind))).toEqual(new Set(['every', 'days', 'once']))
  })
  for (const c of table.cases) {
    it(`${c.expression} in ${c.timezone}`, () => {
      expect(expressionOf(c.form)).toEqual({ expression: c.expression })
      const cadence: Cadence = readCadence(c.description)
      expect(whenOf({ expression: c.expression, timezone: c.timezone, cadence }, clock)).toEqual({
        form: c.form,
        timezone: c.timezone,
      })
    })
  }
})

describe('a form', () => {
  it('offers only intervals that come out even', () => {
    for (const every of INTERVALS)
      expect(expressionOf({ kind: 'every', every }), String(every)).toHaveProperty('expression')
    expect(expressionOf({ kind: 'every', every: 45 * MINUTE })).toEqual({
      error: 'Every 45 minutes does not come out even in an hour',
    })
    expect(expressionOf({ kind: 'every', every: 5 * HOUR })).toEqual({
      error: 'Every 5 hours does not come out even in a day',
    })
    expect(expressionOf({ kind: 'every', every: 90 * MINUTE })).toHaveProperty('error')
    expect(expressionOf({ kind: 'every', every: 24 * HOUR })).toHaveProperty('error')
    expect(expressionOf({ kind: 'every', every: 7 * SECOND })).toHaveProperty('error')
    expect(expressionOf({ kind: 'every', every: 0 })).toHaveProperty('error')
    expect(expressionOf({ kind: 'every', every: 1500 })).toEqual({
      error: 'Every fraction of a second does not come out even in a minute',
    })
  })

  it('refuses two times one expression would cross into four', () => {
    expect(expressionOf(days(ALL, '09:00', '17:30'))).toHaveProperty('error')
    expect(expressionOf(days(ALL, '09:00', '09:30', '17:00'))).toHaveProperty('error')
  })

  it('refuses what is missing or does not exist', () => {
    expect(expressionOf(days([], '09:00'))).toEqual({ error: 'Choose a day' })
    expect(expressionOf(days(ALL))).toEqual({ error: 'Choose a time' })
    expect(expressionOf(days(ALL, '9:00'))).toEqual({ error: 'Choose a time' })
    expect(expressionOf({ kind: 'once', date: '2027-02-29', time: '09:00' })).toEqual({
      error: 'There is no such date',
    })
    expect(expressionOf({ kind: 'once', date: '2028-02-29', time: '09:00' })).toEqual({
      expression: '0 0 9 29 2 * 2028',
    })
    expect(expressionOf({ kind: 'expression', expression: ' 0  0 12 1 *  * ' })).toEqual({ expression: '0 0 12 1 * *' })
    expect(expressionOf({ kind: 'expression', expression: ' ' })).toHaveProperty('error')
  })

  it('reads as a sentence', () => {
    expect(words(days([0, 1, 2, 3, 4], '09:00'))).toBe('Every [weekday] at [09:00] in [São Paulo]')
    expect(words(days([0, 2, 4], '09:00', '17:00'))).toBe(
      'Every [Mon, Wed and Fri] at [09:00 and 17:00] in [São Paulo]',
    )
    expect(words(days([5, 6], '10:00'), 'UTC')).toBe('Every [weekend day] at [10:00] in [UTC]')
    expect(words({ kind: 'every', every: 15 * MINUTE })).toBe('Every [15 minutes]')
    expect(words({ kind: 'every', every: HOUR })).toBe('Every [hour]')
    expect(words({ kind: 'every', every: 6 * HOUR })).toBe('Every [6 hours] , from midnight in [São Paulo]')
    expect(words({ kind: 'once', date: '2026-12-24', time: '16:00' })).toBe(
      'Once, on [Thu 24 December] at [16:00] in [São Paulo]',
    )
    expect(dateWord('2027-01-01', 2026)).toBe('Fri 1 January 2027')
  })

  it('changes kind and keeps the time', () => {
    const form = days([0], '16:00')
    expect(turnInto('once', form, clock, NOW)).toEqual({ kind: 'once', date: '2026-12-18', time: '16:00' })
    // 09:00 has passed: tomorrow.
    expect(turnInto('once', days([0], '09:00'), clock, NOW)).toEqual({
      kind: 'once',
      date: '2026-12-19',
      time: '09:00',
    })
    expect(turnInto('once', days([0], '09:00'), clock, at(13, 12))).toMatchObject({ date: '2027-01-01' })
    expect(turnInto('expression', form, clock, NOW)).toEqual({ kind: 'expression', expression: '0 0 16 * * Mon' })
    expect(turnInto('days', { kind: 'once', date: '2026-12-24', time: '07:15' }, clock, NOW)).toEqual(
      days(ALL, '07:15'),
    )
    expect(turnInto('days', form, clock, NOW)).toBe(form)
  })

  it('moves by ten minutes, inside its day', () => {
    expect(moved(days([0], '09:00'), 10)).toEqual(days([0], '09:10'))
    expect(moved(days([0], '09:00', '23:55'), 10)).toBeNull()
    expect(moved({ kind: 'every', every: HOUR }, 10)).toBeNull()
  })
})

describe('a schedule no sentence says', () => {
  const none = { kind: 'custom' } as const
  it('stays an expression, as it is', () => {
    for (const expression of ['0 0 12 1 * *', '0 */7 * * * *', '0 5-59/15 * * * *', '0 0 9 * * 2-6']) {
      expect(whenOf({ expression, timezone: 'UTC', cadence: none }, clock)).toEqual({
        form: { kind: 'expression', expression },
        timezone: 'UTC',
      })
    }
  })
  it('also when the picker could not show its seconds', () => {
    const cadence: Cadence = { kind: 'days', days: [0], times: ['09:00:30'], timezone: 'UTC' }
    expect(whenOf({ expression: '30 0 9 * * Mon', timezone: 'UTC', cadence }, clock).form.kind).toBe('expression')
  })
  it('one in UTC is read on the person’s clock, where the worker says it can be', () => {
    const cadence: Cadence = { kind: 'days', days: ALL, times: ['03:00'], timezone: 'America/Sao_Paulo' }
    expect(whenOf({ expression: '0 0 6 * * *', timezone: 'UTC', cadence }, clock)).toEqual({
      form: days(ALL, '03:00'),
      timezone: 'America/Sao_Paulo',
    })
  })
})
