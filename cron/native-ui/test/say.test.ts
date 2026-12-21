/** The typed line: read whole, or refused with a reason. */
import { describe, expect, it } from 'vitest'
import { say } from '../src/model/say'
import { expressionOf } from '../src/model/sentence'
import type { Clock } from '../src/model/time'
import { NOW } from './data'

// Friday 18 December 2026, 14:26:48 in São Paulo.
const clock: Clock = { timezone: 'America/Sao_Paulo', now: NOW, offsets: [{ from: 0, seconds: -10800 }] }
const zones = ['America/Sao_Paulo', 'UTC', 'Europe/Lisbon', 'America/New_York']
const read = (line: string) => say(line, clock, NOW, zones)
/** The expression, with the timezone and the rest after it. */
const expr = (line: string) => {
  const s = read(line)
  if ('why' in s) return `? ${s.why}`
  const e = expressionOf(s.form)
  return ['expression' in e ? e.expression : e.error, s.timezone, s.task].filter(Boolean).join(' | ')
}

describe('understands', () => {
  const lines: [string, string][] = [
    ['weekdays at 9, summarise open PRs', '0 0 9 * * Mon-Fri | summarise open PRs'],
    ['every weekday at 9:30', '0 30 9 * * Mon-Fri'],
    ['Every day at 9am', '0 0 9 * * *'],
    ['daily at 9 pm', '0 0 21 * * *'],
    ['daily at 9 p.m.', '0 0 21 * * *'],
    ['every day at noon', '0 0 12 * * *'],
    ['every day at midnight', '0 0 0 * * *'],
    ['every day at 12am', '0 0 0 * * *'],
    ['every day at 12pm', '0 0 12 * * *'],
    ['every day at 8 in the evening', '0 0 20 * * *'],
    ['every day at 8 o’clock in the morning', '0 0 8 * * *'],
    ['at 9 every weekday', '0 0 9 * * Mon-Fri'],
    ['every Monday at 08:00', '0 0 8 * * Mon'],
    ['Mondays at 8', '0 0 8 * * Mon'],
    ['on Mondays and Thursdays at 18h30', '0 30 18 * * Mon,Thu'],
    ['every Mon, Wed and Fri at 9', '0 0 9 * * Mon,Wed,Fri'],
    ['Monday to Friday at 9', '0 0 9 * * Mon-Fri'],
    ['mon-fri at 9', '0 0 9 * * Mon-Fri'],
    ['fri-mon at 9', '0 0 9 * * Mon,Fri,Sat,Sun'],
    ['weekends at 10:15', '0 15 10 * * Sat,Sun'],
    ['every day at 9 and 17', '0 0 9,17 * * *'],
    ['every day at 9, 13 and 17', '0 0 9,13,17 * * *'],
    ['every day at 9, 5 reports', '0 0 9 * * * | 5 reports'],
    ['every 15 minutes', '0 */15 * * * *'],
    ['every 15min, sync the inventory', '0 */15 * * * * | sync the inventory'],
    ['every ten seconds', '*/10 * * * * *'],
    ['every minute', '0 * * * * *'],
    ['every half hour', '0 */30 * * * *'],
    ['hourly', '0 0 * * * *'],
    // Within hours of the day: by the hour the last one is at the end, by the minute it stops before it.
    ['every 2 hours from 8 to 18 on weekdays', '0 0 8,10,12,14,16,18 * * Mon-Fri'],
    ['every 2 hours from 8 to 18', '0 0 8,10,12,14,16,18 * * *'],
    ['weekdays every 3 hours from 9 to 18', '0 0 9,12,15,18 * * Mon-Fri'],
    ['every hour from 8:30 to 11, check the queue', '0 30 8,9,10 * * * | check the queue'],
    ['every 15 minutes between 9 and 17', '0 */15 9-16 * * *'],
    ['every 30 minutes, 9am–5pm, weekdays', '0 */30 9-16 * * Mon-Fri'],
    ['every 30 minutes 9am-5pm on weekdays', '0 */30 9-16 * * Mon-Fri'],
    ['every 10 minutes from 09:00 to 12:00 every Monday', '0 */10 9-11 * * Mon'],
    ['every 20 minutes 9-17', '0 */20 9-16 * * *'],
    ['every 2 hours, check the certificates', '0 0 */2 * * * | check the certificates'],
    ['tomorrow at 16:00', '0 0 16 19 12 * 2026'],
    ['today at 4pm, remind me of the freeze', '0 0 16 18 12 * 2026 | remind me of the freeze'],
    ['once on Monday at 9', '0 0 9 21 12 * 2026'],
    ['next Friday at 9', '0 0 9 25 12 * 2026'],
    ['24 December at 16:00', '0 0 16 24 12 * 2026'],
    ['on Dec 24th at 16:00', '0 0 16 24 12 * 2026'],
    ['1 March at 9', '0 0 9 1 3 * 2027'],
    ['2027-02-03 at 9', '0 0 9 3 2 * 2027'],
    // A wait says whose clock its time is on: the form may be on another.
    ['in 30 minutes, check the deploy', '0 57 14 18 12 * 2026 | America/Sao_Paulo | check the deploy'],
    ['in 2 hours', '0 27 16 18 12 * 2026 | America/Sao_Paulo'],
    ['weekdays at 9 in UTC', '0 0 9 * * Mon-Fri | UTC'],
    ['weekdays at 9 in Lisbon, open the shop', '0 0 9 * * Mon-Fri | Europe/Lisbon | open the shop'],
    ['weekdays at 9 in new york', '0 0 9 * * Mon-Fri | America/New_York'],
    ['weekdays at 9 in São Paulo', '0 0 9 * * Mon-Fri | America/Sao_Paulo'],
    ['weekdays at 9 in Asia/Tokyo', '0 0 9 * * Mon-Fri | Asia/Tokyo'],
    ['summarise open PRs every weekday at 9', '0 0 9 * * Mon-Fri | summarise open PRs'],
    ['Send the weekly report every Friday at 17:30', '0 30 17 * * Fri | Send the weekly report'],
    ['send the Monday report, every Friday at 9', '0 0 9 * * Fri | send the Monday report'],
    ['back up Postgres daily at 3', '0 0 3 * * * | back up Postgres'],
    ['check the deploy in 30 minutes', '0 57 14 18 12 * 2026 | America/Sao_Paulo | check the deploy'],
    ['weekdays at 9, prepare the 10:30 meeting', '0 0 9 * * Mon-Fri | prepare the 10:30 meeting'],
    ['turn the lights on every day at 18:00', '0 0 18 * * * | turn the lights on'],
    ['every day at 9 then water the plants', '0 0 9 * * * | water the plants'],
    ['0 */15 * * * *', '0 */15 * * * *'],
    ['*/5 * * * *', '0 */5 * * * *'],
    ['30 9 * * Mon-Fri', '0 30 9 * * Mon-Fri'],
  ]
  for (const [line, want] of lines) it(line, () => expect(expr(line)).toBe(want))
})

describe('a wait is an instant', () => {
  // New York on 1 November 2026: 01:00 to 02:00 comes twice, at 05:00 and at 06:00 UTC.
  const back = Date.UTC(2026, 10, 1, 6)
  const newYork: Clock = {
    timezone: 'America/New_York',
    now: back,
    offsets: [
      { from: 0, seconds: -4 * 3600 },
      { from: back, seconds: -5 * 3600 },
    ],
  }
  const said = (line: string, now: number) => {
    const s = say(line, newYork, now)
    return 'why' in s || s.form.kind !== 'once' ? s : [s.form.date, s.form.time, s.timezone]
  }

  it('on the person’s clock, whatever the form was on', () => {
    expect(said('in 30 minutes', back - 5 * 3_600_000)).toEqual(['2026-10-31', '21:30', 'America/New_York'])
  })

  it('in UTC when that clock shows it twice, or does not know that far', () => {
    expect(said('in 20 minutes', back - 60 * 60_000)).toEqual(['2026-11-01', '01:20', 'America/New_York'])
    expect(said('in 20 minutes', back)).toEqual(['2026-11-01', '06:20', 'UTC'])
    expect(said('in 9000 hours', back)).toEqual(['2027-11-11', '06:00', 'UTC'])
  })
})

describe('never guesses', () => {
  const lines: [string, RegExp][] = [
    ['', /Try/],
    ['summarise open PRs', /did not understand when/],
    ['weekdays', /At what time/],
    ['every day, summarise open PRs', /At what time/],
    ['at 9', /On which days/],
    ['call Bob at 9', /On which days/],
    ['once at 9', /On which day/],
    ['Monday at 9', /Once, or every Monday/],
    ['weekdays at 9 except holidays', /“except holidays” is more than/],
    ['weekdays at 9, except holidays', /“except holidays” is more than/],
    ['every 2 hours from 18 to 8', /crosses midnight/],
    ['every 15 minutes from 9:30 to 17', /whole hours/],
    ['every 45 minutes from 9 to 17', /does not come out even in an hour/],
    ['every 0 hours from 9 to 17', /Every 0 hours is never/],
    ['weekdays every 0 hours from 9 to 17', /Every 0 hours is never/],
    ['every 0h from 9 to 17', /Every 0h is never/],
    ['every 0 minutes', /Every 0 minutes is never/],
    // Words that every object has a member of.
    ['mon-constructor at 9', /On which days/],
    ['every mon-constructor at 9', /did not understand/],
    ['monday to constructor at 9', /did not understand|Once, or every/],
    ['every constructor hours', /did not understand/],
    ['in 30 constructor', /did not understand/],
    ['3 constructor at 9', /On which days/],
    ['every 10 seconds from 9 to 17', /by the minute or by the hour/],
    ['every day at 9 for two weeks', /“for two weeks” is more than/],
    ['every day at 9 until Friday', /more than/],
    ['weekdays at 9 summarise open PRs', /understood “weekdays at 9” but not “summarise open PRs”/],
    ['Mondays at 9, Tuesdays at 10', /two schedules/],
    ['weekdays at 9, write to Bob every Friday at 10', /two schedules/],
    ['Tuesdays at 10 and Mondays at 9', /two schedules|more than/],
    ['every minutes', /did not understand/],
    ['every 45 minutes', /does not come out even in an hour/],
    ['every 5 hours', /does not come out even in a day/],
    ['every 2 days at 9', /can’t count days/],
    ['every other day at 9', /can’t skip every other/],
    ['every second Monday at 9', /can’t skip every other monday/],
    ['not every weekday at 9', /did not understand|On which days/],
    ['every day at 25:00', /At what time/],
    ['every day at 9:75', /At what time/],
    ['every day at 13pm', /At what time/],
    ['every day at 9:00 and 17:30', /need a schedule each/],
    ['today at 9', /already passed/],
    ['2025-01-01 at 9', /already passed/],
    ['31 February at 9', /There is no/],
    ['tomorrow at 9 and 17', /Once is one time/],
    ['weekdays at 9 in Atlantis', /don’t know the time zone of “Atlantis”/],
    ['on the first of the month at 9', /day of the month/],
    ['weekdays at 9 in', /In which time zone/],
    ['in 30 minutes in Lisbon', /needs no time zone/],
    ['0 9 * * 1', /1 is Sunday/],
    ['segunda a sexta às 9', /did not understand|On which days/],
  ]
  for (const [line, want] of lines)
    it(line || '(nothing)', () => expect(read(line)).toEqual({ why: expect.stringMatching(want) }))

  it('whatever a person types, it answers; and never with an expression the form can’t say', () => {
    // Words of the grammar in any order: no crash, no half-read schedule.
    const bits =
      'every weekday at 9 , and 17:30 in UTC mondays tomorrow once 15 minutes on 24 december then except pm'.split(' ')
    let seed = 7
    const next = () => {
      seed = (seed + 0x6d2b79f5) | 0
      const t = Math.imul(seed ^ (seed >>> 15), 1 | seed)
      return (t ^ (t >>> 14)) >>> 0
    }
    let read_ = 0
    for (let i = 0; i < 20_000; i++) {
      const line = Array.from({ length: 1 + (next() % 8) }, () => bits[next() % bits.length]).join(' ')
      const s = say(line, clock, NOW, zones)
      if ('why' in s) {
        expect(s.why.length, line).toBeGreaterThan(0)
        continue
      }
      read_++
      expect(expressionOf(s.form), line).toHaveProperty('expression')
      // A word that bends a schedule never ends up silently in what it does.
      expect(/^(except|every|at|in|on)\b/.test(s.task ?? ''), line).toBe(false)
    }
    expect(read_).toBeGreaterThan(100)
    expect(read_).toBeLessThan(10_000)
  })
})
