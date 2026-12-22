import { describe, expect, it } from 'vitest'
import {
  agoOf,
  dayOf,
  doesOf,
  everyFrom,
  expressionOf,
  housekeepingLane,
  laneOf,
  lastOf,
  nextOf,
  ownerOf,
  phraseOf,
  runBars,
  runStarted,
  scheduleCounts,
  scheduleName,
  type ScheduleRow,
  scheduleWords,
  sortSchedules,
  splitHousekeeping,
  startsOf,
  tookOf,
  weekOf,
  whenOf,
} from './schedules-model'

const ZONE = 'Europe/Lisbon'
// A Wednesday, 14:00 on the machine that runs the test.
const NOW = new Date(2030, 0, 2, 14, 0).getTime()
const at = (days: number, h: number, m = 0) => new Date(2030, 0, 2 + days, h, m).getTime()
const DAY = dayOf(NOW)
const row = (over: Partial<ScheduleRow> = {}): ScheduleRow => ({
  id: 'r', origin: 'saved', name: 'Daily report', owner: { kind: 'person' }, target: { agent: { prompt: 'Write the daily report\nWith numbers.' } }, expression: '0 0 6 * * *', timezone: ZONE,
  description: { kind: 'daily', times: ['06:00'], timezone: ZONE }, per_day: 1, enabled: true, next_at: at(1, 6), since: at(-9, 6), fires: 9, failed: 0, ...over,
})
const CODE = { origin: 'code' as const, owner: { kind: 'worker' as const, name: 'orders' }, target: { function_id: 'orders::sync' } }

describe('when it fires, in words', () => {
  const phrase = (over: Partial<ScheduleRow>) => phraseOf(row(over), NOW, ZONE)
  it('says the usual ones the way a person does', () => {
    expect(phrase({})).toBe('Every day at 06:00')
    expect(phrase({ description: { kind: 'every', every_ms: 3_600_000, phase_ms: 0 } })).toBe('Every hour')
    expect(phrase({ description: { kind: 'every', every_ms: 21_600_000, phase_ms: 0 } })).toBe('Every 6 hours')
    expect(phrase({ description: { kind: 'weekly', days: ['Mon'], times: ['18:00'], timezone: ZONE } })).toBe('Mondays at 18:00')
    expect(phrase({ description: { kind: 'weekly', days: ['Mon', 'Thu'], times: ['09:00', '18:00'], timezone: ZONE } })).toBe('Mon and Thu at 09:00 and 18:00')
    expect(phrase({ description: { kind: 'weekdays', times: ['09:00'], timezone: ZONE } })).toBe('Weekdays at 09:00')
    expect(phrase({ description: { kind: 'once', at: at(1, 9) } })).toBe('Once, tomorrow, 09:00')
  })
  it('names the place of a clock that is not the person’s, and shows the rule nobody can say', () => {
    expect(phrase({ timezone: 'America/New_York', description: { kind: 'daily', times: ['06:00'], timezone: 'America/New_York' } })).toBe('Every day at 06:00 in New York')
    expect(phrase({ expression: '0 0 6 1-7 * 1', description: { kind: 'custom' } })).toBe('0 0 6 1-7 * 1')
  })
  it('says the next one by the day, and why there is none', () => {
    expect(nextOf(row(), NOW)).toEqual({ word: 'Tomorrow, 06:00', at: true })
    expect(nextOf(row({ next_at: NOW + 22 * 60_000 }), NOW).word).toBe('In 22 min')
    expect(nextOf(row({ next_at: at(4, 18) }), NOW).word).toBe('Sun, 18:00')
    expect(nextOf(row({ enabled: false }), NOW)).toEqual({ word: 'Paused', at: false })
    expect(nextOf(row({ ...CODE, enabled: false }), NOW).word).toBe('Its worker is away')
    expect(nextOf(row({ broken: 'x' }), NOW).word).toBe("Can't run")
    expect(nextOf(row({ next_at: undefined }), NOW).word).toBe('Ended')
  })
  it('says how long ago and how long it took', () => {
    expect(whenOf(at(-1, 6), NOW)).toBe('Yesterday, 06:00')
    expect(whenOf(at(-10, 6), NOW)).toBe('23 Dec, 06:00')
    expect([agoOf(NOW - 5000, NOW), agoOf(at(0, 6), NOW), agoOf(at(-3, 6), NOW)]).toEqual(['just now', '8 h ago', '3 d ago'])
    expect([tookOf(400), tookOf(240_000), tookOf(3_900_000)]).toEqual(['1 s', '4 min', '1 h 5 min'])
  })
})

describe('the day as a lane', () => {
  it('puts what ran, what is next and what comes later on the clock', () => {
    const fires = [at(0, 0), at(0, 6), at(0, 12), at(0, 18)]
    const lane = laneOf(row({ next_at: at(0, 18) }), { id: 'r', fires, runs: [{ id: '1', at: at(0, 6), status: 'failed' }] }, DAY, NOW)
    expect(lane.marks.map((m) => [m.x, m.kind])).toEqual([[0, 'ok'], [25, 'failed'], [50, 'ok'], [75, 'next']])
    expect(Math.round(lane.now)).toBe(58)
    expect(lane.label).toBe('Today: 2 ran, 1 failed, next at 18:00')
  })
  it('never says a call of code or of a chat went well, only that it went out', () => {
    expect(laneOf(row(CODE), { id: 'r', fires: [at(0, 6)] }, DAY, NOW).marks[0]?.kind).toBe('sent')
    expect(lastOf(row({ ...CODE, last: { id: '1', status: 'ok', started_at: at(0, 6) } }), undefined, NOW)).toMatchObject({ tone: 'sent', word: 'Sent' })
    expect(lastOf(row({ ...CODE, last: { id: '1', status: 'failed', started_at: at(0, 6) } }), undefined, NOW)).toMatchObject({ tone: 'failed', word: 'Failed' })
    expect(lastOf(row({ ...CODE, last: undefined }), { id: 'r', fires: [at(0, 6), at(0, 18)] }, NOW)).toEqual({ tone: 'sent', word: 'Sent', at: at(0, 6) })
  })
  it('does not claim a run from before the history begins', () => {
    expect(laneOf(row(), { id: 'r', fires: [at(0, 6)], known_from: at(0, 9) }, DAY, NOW).marks[0]?.kind).toBe('sent')
  })
  it('hatches what is paused or cannot run', () => {
    expect(laneOf(row({ enabled: false }), undefined, DAY, NOW)).toMatchObject({ off: true, marks: [], label: 'Paused' })
    expect(laneOf(row({ broken: 'x' }), undefined, DAY, NOW).label).toBe("Can't run")
  })
  it('draws ticks for what runs all the time, keeping the failures', () => {
    const lane = laneOf(row(), { id: 'r', band: { every_ms: 60_000, count: 1440, spans: [DAY] }, runs: [{ id: '1', at: at(0, 12), status: 'failed' }] }, DAY, NOW)
    expect(lane.marks.filter((m) => m.kind === 'tick')).toHaveLength(47)
    expect(lane.marks.at(-1)).toMatchObject({ kind: 'failed', x: 50 })
    expect(lane.label).toBe('1440 times today, 1 failed')
  })
  it('is one lane for all the housekeeping', () => {
    const rows = [row({ id: 'a', internal: true }), row({ id: 'b', internal: true })]
    const lane = housekeepingLane(rows, new Map([['a', { id: 'a', fires: [at(0, 6)] }], ['b', { id: 'b', fires: [at(0, 6), at(0, 12)] }]]), DAY, NOW)
    expect(lane.marks.map((m) => m.x)).toEqual([25, 50])
  })
})

describe('the list', () => {
  const rows = [row({ id: 'late', name: 'B', next_at: at(1, 6) }), row({ id: 'off', name: 'A', enabled: false, next_at: undefined }), row({ id: 'soon', name: 'C', next_at: at(0, 15), last: { id: '1', status: 'failed' } }), row({ id: 'own', internal: true, last: { id: '2', status: 'failed' } })]
  it('puts the next first and what is paused last, and folds the housekeeping apart', () => {
    const split = splitHousekeeping(rows)
    expect(split.internal.map((r) => r.id)).toEqual(['own'])
    expect(sortSchedules(split.rows, 'next').map((r) => r.id)).toEqual(['soon', 'late', 'off'])
    expect(sortSchedules(split.rows, 'name').map((r) => r.id)).toEqual(['off', 'late', 'soon'])
    expect(scheduleCounts(split.rows)).toEqual({ total: 3, failed: 1, paused: 1 })
    expect(scheduleWords({ total: 1, failed: 0, paused: 0 }).map((w) => `${w.n} ${w.word}`)).toEqual(['1 schedule'])
  })
  it('names it, says what it starts and who owns it', () => {
    expect(doesOf(row()).word).toBe('Write the daily report')
    expect([startsOf(row()), startsOf(row(CODE)), startsOf(row({ target: { function_id: 'workflow::start' } }))]).toEqual(['agent', 'function', 'workflow'])
    expect(doesOf(row({ target: { function_id: 'workflow::start', input: { name: 'Release' } } }))).toEqual({ word: 'Release', mono: false })
    expect(scheduleName(row({ ...CODE, name: undefined }))).toEqual({ name: 'orders::sync', mono: true })
    expect([ownerOf(row()).word, ownerOf(row(CODE)).word, ownerOf(row({ owner: { kind: 'chat', name: 'x' } })).word]).toEqual(['You', 'orders', 'The chat'])
  })
})

describe('the last runs', () => {
  it('draws the oldest first, as tall as it took, and never too short to see', () => {
    const bars = runBars([{ id: 'c', status: 'ok', took_ms: 1000 }, { id: 'b', status: 'failed', took_ms: 100_000 }, { id: 'a', status: 'sent' }])
    expect(bars).toMatchObject([{ id: 'b', height: 100, tone: 'failed' }, { id: 'c', height: 12, tone: 'ok' }])
    expect(bars[0]?.label).toBe('Run 1 of 2, failed, 2 min')
  })
  it('finds the workflow run a call started by when it began', () => {
    const run = { id: '1', status: 'ok' as const, started_at: 1000, took_ms: 500 }
    const w = (id: string, started_at: number) => ({ id, kind: 'workflow.run', started_at })
    expect(runStarted(run, [w('before', 900), w('mine', 1200), w('after', 9000)])?.id).toBe('mine')
    expect(runStarted(run, [w('after', 9000)])).toBeNull()
  })
})

describe('Every…', () => {
  it('writes the rule cron reads, and reads it back', () => {
    expect(expressionOf({ day: 'day', time: '06:05' })).toBe('0 5 6 * * *')
    expect(expressionOf({ day: 'MON', time: '18:00' })).toBe('0 0 18 * * MON')
    expect(expressionOf({ day: 'day', time: '' })).toBeNull()
    expect(everyFrom(row(), ZONE)).toEqual({ day: 'day', time: '06:00' })
    expect(everyFrom(row({ description: { kind: 'weekly', days: ['Mon'], times: ['18:00'], timezone: ZONE } }), ZONE)).toEqual({ day: 'MON', time: '18:00' })
  })
  it('leaves alone a rule the two pickers cannot say', () => {
    expect(everyFrom(row(), 'America/New_York')).toBeNull()
    expect(everyFrom(row({ description: { kind: 'daily', times: ['06:00', '18:00'], timezone: ZONE } }), ZONE)).toBeNull()
    expect(everyFrom(row({ description: { kind: 'every', every_ms: 3_600_000, phase_ms: 0 } }), ZONE)).toBeNull()
  })
  it('starts the week on the first day it can still run', () => {
    expect(weekOf([at(1, 6), at(2, 6)], NOW).slice(0, 3)).toEqual([{ day: 'Thu', runs: true, next: true }, { day: 'Fri', runs: true, next: false }, { day: 'Sat', runs: false, next: false }])
    expect(weekOf([at(0, 18)], NOW)[0]).toEqual({ day: 'Wed', runs: true, next: true })
  })
})
