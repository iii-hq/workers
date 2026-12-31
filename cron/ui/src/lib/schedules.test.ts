import { describe, expect, it } from 'vitest'
import {
  cadenceLabel,
  nextOf,
  readSchedules,
  runLabel,
  runWords,
  type Schedule,
  scheduleLine,
  untilRun,
  works,
  zoneLabel,
} from './schedules'

const NOW = Date.UTC(2026, 11, 27, 12, 0, 0)
const MINUTE = 60_000

const row = (over: Record<string, unknown> = {}) => ({
  id: 'a',
  origin: 'saved',
  name: 'Keep going',
  expression: '0 */30 * * * *',
  timezone: 'UTC',
  description: { kind: 'every', every_ms: 30 * MINUTE, phase_ms: 0 },
  enabled: true,
  next_at: NOW + 12 * MINUTE,
  running: 0,
  target: { agent: { session_id: 'main', chat: 'main' } },
  ...over,
})
const one = (over: Record<string, unknown> = {}, store = 'ready'): Schedule => {
  const [schedule] = readSchedules({ store, schedules: [row(over)] })
  if (!schedule) throw new Error('not read')
  return schedule
}

describe('readSchedules', () => {
  it('keeps the saved ones, in the order they come', () => {
    const answer = {
      store: 'ready',
      schedules: [row({ id: 'b' }), row({ id: 'code', origin: 'code' }), row({ id: 'chat', origin: 'chat' }), row()],
    }
    expect(readSchedules(answer).map((schedule) => schedule.id)).toEqual(['b', 'a'])
  })

  it('leaves out an entry it cannot read, and keeps the others', () => {
    const answer = { schedules: [null, 'x', { origin: 'saved' }, row({ id: '' }), row()] }
    expect(readSchedules(answer).map((schedule) => schedule.id)).toEqual(['a'])
    expect(readSchedules(undefined)).toEqual([])
    expect(readSchedules({ schedules: 'none' })).toEqual([])
  })

  it('knows the chat a prompt goes to: the one chosen, or its own', () => {
    expect(one().chat).toBe('main')
    expect(one({ target: { agent: { chat: 'cron-a' } } }).chat).toBe('cron-a')
    // From a worker that does not say `chat` yet.
    expect(one({ target: { agent: { session_id: 'main' } } }).chat).toBe('main')
  })

  it('knows no chat for a function, for a prompt that names none, or for a broken one', () => {
    expect(one({ target: { function_id: 'backup::run' } }).chat).toBeUndefined()
    expect(one({ target: { agent: { model: 'm' } } }).chat).toBeUndefined()
    expect(one({ target: undefined, broken: 'from a newer version' }).chat).toBeUndefined()
  })
})

describe('when it runs, in words', () => {
  const words = (description: unknown, over: Record<string, unknown> = {}) =>
    cadenceLabel(one({ description, ...over }), 'UTC', NOW)

  it('says an interval in its largest whole unit', () => {
    const every = (every_ms: number) => words({ kind: 'every', every_ms, phase_ms: 0 })
    expect(every(1_000)).toBe('Every second')
    expect(every(45_000)).toBe('Every 45 sec')
    expect(every(MINUTE)).toBe('Every minute')
    expect(every(30 * MINUTE)).toBe('Every 30 min')
    expect(every(90 * MINUTE)).toBe('Every 90 min')
    expect(every(60 * MINUTE)).toBe('Every hour')
    expect(every(120 * MINUTE)).toBe('Every 2 h')
    expect(every(1440 * MINUTE)).toBe('Every day')
  })

  it('says the days and the times', () => {
    const at = { times: ['16:30'], timezone: 'UTC' }
    expect(words({ kind: 'daily', ...at })).toMatch(/^Daily at .*30/)
    expect(words({ kind: 'weekdays', ...at })).toMatch(/^Weekdays at /)
    expect(words({ kind: 'weekly', days: ['Mon', 'Thu'], ...at })).toMatch(/^Mon, Thu at /)
  })

  it("names a timezone only where it is not the reader's", () => {
    const daily = (timezone: string) => words({ kind: 'daily', times: ['16:30'], timezone })
    expect(daily('UTC')).not.toContain('UTC')
    expect(daily('Asia/Tokyo')).toMatch(/ GMT\+9$/)
    expect(cadenceLabel(one({ description: { kind: 'custom' } }), 'Asia/Tokyo', NOW)).toBe('0 */30 * * * * UTC')
  })

  it('shows the expression when nothing else says it', () => {
    expect(words({ kind: 'custom' })).toBe('0 */30 * * * *')
    expect(words({ kind: 'yearly' })).toBe('0 */30 * * * *')
    expect(words({ kind: 'daily', times: [] })).toBe('0 */30 * * * *')
  })

  it('survives a timezone it does not know', () => {
    expect(zoneLabel('Mars/Olympus', NOW)).toBe('Mars/Olympus')
  })
})

describe('the second line', () => {
  const line = (over: Record<string, unknown> = {}, store?: string) => scheduleLine(one(over, store), 'UTC', NOW)

  it('says what comes next', () => {
    expect(line()).toBe('Every 30 min · next in 12m')
    expect(line({ enabled: false, next_at: undefined })).toBe('Every 30 min · paused')
    expect(line({ next_at: undefined })).toBe('Every 30 min · no more runs')
  })

  it('does not take a schedule for ended while the state worker is away', () => {
    expect(line({ next_at: undefined }, 'none')).toBe('Every 30 min · waits for the state worker')
  })

  it('says first that it waits, and until when', () => {
    const waits = (waiting: Record<string, unknown>) => line({ waiting })
    const at = NOW + 3 * 60 * MINUTE
    const limit = { reason: 'limit', since: NOW - MINUTE, passed: 1, until: at, provider_named: true }
    expect(waits(limit)).toMatch(/^Waits for the limit, goes on at .*:00.* · Every 30 min$/)
    expect(line({ waiting: limit, expires_at: at })).toMatch(/^Waits for the limit, and ends before it is back · /)
    // Nobody named a time: the worker's guess is none to show, past or to come.
    for (const until of [at, NOW - 1, undefined])
      expect(waits({ ...limit, provider_named: false, until })).toBe(
        'Waits for the limit, tries again by itself · Every 30 min',
      )
    expect(waits({ ...limit, until: NOW + 3 * 1440 * MINUTE })).toMatch(/at .*30/)
    expect(waits({ ...limit, until: NOW - 1 })).toContain('goes on in a moment')
    // From a newer worker.
    expect(waits({ ...limit, reason: 'asleep' })).toContain('Waits for its model, ')
    // Paused, it waits for nothing.
    expect(line({ waiting: limit, enabled: false })).toBe('Every 30 min · paused')
  })

  it('says of a run on its way when it is tried again, but not where only a person can help', () => {
    const at = NOW + 3 * 60 * MINUTE
    const away = { reason: 'provider_away', since: NOW - MINUTE, until: at, provider_named: false, run_id: 'r1' }
    const waits = (waiting: Record<string, unknown>) => line({ running: 1, waiting, expires_at: NOW + MINUTE })
    // The end of the schedule is none of a run that has started.
    expect(waits(away)).toMatch(/^Waits for its provider, tries again at .*:00.* · Every 30 min$/)
    expect(waits({ ...away, reason: 'limit', provider_named: true })).toMatch(/^Waits for the limit, goes on at /)
    expect(waits({ ...away, reason: 'signed_out' })).toBe('Waits until somebody signs in · Every 30 min')
    const row = one({ running: 1, waiting: away })
    expect([works(row), nextOf(row), runLabel(row)]).toEqual([false, at, 'Try again now'])
    expect(runWords(row)).toBe('Its run goes on by itself when its model can work again')
    expect(runWords(one({ running: 1, waiting: { ...away, reason: 'signed_out' } }))).toMatch(
      /^Sign in to its provider/,
    )
    // Others wait behind a run at work.
    expect(works(one({ running: 1, waiting: { reason: 'limit', passed: 2 } }))).toBe(true)
  })

  it('counts the time it waits until as its next one, not the ones that pass meanwhile', () => {
    const waiting = { reason: 'limit', until: NOW + 90 * MINUTE, provider_named: true, passed: 2 }
    expect(nextOf(one())).toBe(NOW + 12 * MINUTE)
    expect(nextOf(one({ waiting }))).toBe(NOW + 90 * MINUTE)
    expect(nextOf(one({ waiting: { ...waiting, provider_named: false } }))).toBeUndefined()
    expect(nextOf(one({ waiting, expires_at: NOW + 60 * MINUTE }))).toBeUndefined()
    expect(nextOf(one({ waiting, enabled: false }))).toBeUndefined()
    expect(nextOf({ ...one({ waiting }), stopped: true })).toBeUndefined()
  })

  it('counts down', () => {
    expect(untilRun(NOW + 30_000, NOW)).toBe('in under a minute')
    expect(untilRun(NOW - 5_000, NOW)).toBe('in under a minute')
    expect(untilRun(NOW + 59 * MINUTE, NOW)).toBe('in 59m')
    expect(untilRun(NOW + 180 * MINUTE, NOW)).toBe('in 3h')
    expect(untilRun(NOW + 3 * 1440 * MINUTE, NOW)).toBe('in 3d')
  })
})

describe('how it is doing', () => {
  it('says it in words, with the reason of a run that went wrong', () => {
    expect(runWords(one())).toBe('Has not run yet')
    expect(runWords(one({ last: { status: 'ok', nothing_to_do: true } }))).toBe('Nothing to do')
    expect(runWords(one({ last: { status: 'ok', nothing_to_do: true, reason: 'no orders' } }))).toBe(
      'Nothing to do: no orders',
    )
    expect(runWords(one({ last: { status: 'failed', error: 'The check timed out' } }))).toContain('The check timed out')
    expect(runWords(one({ last: { status: 'ok' } }))).toBe('Last run went well')
    expect(runWords(one({ last: { status: 'failed', error: 'no answer after 1 h' } }))).toBe(
      'Last run failed: no answer after 1 h',
    )
    expect(runWords(one({ waiting: { reason: 'limit', passed: 7 }, last: { status: 'failed' } }))).toMatch(
      /^7 times have passed; it runs once/,
    )
    expect(runWords(one({ running: 1, last: { status: 'failed' } }))).toBe('Running now')
    expect(runWords(one({ last: { status: 'postponed' } }))).toBe('Last run: postponed')
  })
})
