import { describe, expect, it } from 'vitest'
import {
  barsOf,
  agoOf,
  type Clock,
  cadenceOf,
  dayOf,
  daysOf,
  doesOf,
  everyFrom,
  expressionOf,
  heard,
  housekeepingLane,
  lanesOf,
  lastOf,
  nextOf,
  ownedBy,
  ownerOf,
  pickedOf,
  readOne,
  readRuns,
  readSchedules,
  runAt,
  runStarted,
  sayForm,
  scheduleCounts,
  sentNote,
  isAwaited,
  isBehind,
  scheduleName,
  scheduleWords,
  sortSchedules,
  splitHousekeeping,
  startsOf,
  targetWith,
  unsaved,
  weekOf,
  whyOf,
} from './schedules-model'

const ZONE = 'Europe/Lisbon'
// A Wednesday, 14:00 on the machine that runs the test.
const NOW = new Date(2030, 0, 2, 14, 0).getTime()
const at = (days: number, h: number, m = 0) => new Date(2030, 0, 2 + days, h, m).getTime()
const DAY = dayOf(NOW)
const clock: Clock = { timezone: ZONE, now: NOW, offsets: [{ from: 0, seconds: -new Date(NOW).getTimezoneOffset() * 60 }] }

type Wire = Record<string, unknown>
/** As the cron worker answers. */
const wire = (over: Wire = {}): Wire => ({
  id: 'r', origin: 'saved', name: 'Daily report', owner: { kind: 'person' }, target: { agent: { prompt: 'Write the daily report\nWith numbers.' } }, expression: '0 0 6 * * *', timezone: ZONE,
  description: { kind: 'daily', times: ['06:00'], timezone: ZONE }, per_day: 1, enabled: true, next_at: at(1, 6), since: at(-9, 6), fires: 9, failed: 0, revision: 1, ...over,
})
const CODE = { origin: 'code', owner: { kind: 'worker', name: 'orders' }, target: { function_id: 'orders::sync' }, revision: undefined }
const read = (rows: Wire[], fires: Wire[] = []) => readSchedules({ clock, schedules: rows }, { clock, schedules: fires }, DAY)
const one = (over: Wire = {}) => {
  const row = readOne({ schedule: wire(over) })
  if (!row) throw new Error('not a schedule')
  return row
}
/** The newest call of the one schedule, and what Run now was pressed for. */
const known = (run: Wire | null, asked: { after: string | null; at: number } | null = null) => ({
  sent: new Map(run ? [['r', readRuns({ runs: [{ id: '1', scheduled_at: run.started_at, ...run }] }).runs[0]!]] : []),
  asked: new Map(asked ? [['r', asked]] : []),
})
const laneFor = (over: Wire, fires: Wire) => {
  const lane = lanesOf(read([wire(over)], [{ id: 'r', fires: [], runs: [], ...fires }]), NOW).get('r')
  if (!lane) throw new Error('no lane')
  return lane
}

describe('when it fires, in the cron app’s words', () => {
  const said = (over: Wire) => cadenceOf(one(over), clock, NOW)
  it('says each kind of rule', () => {
    expect(said({})).toBe('Every day at 06:00')
    expect(said({ description: { kind: 'every', every_ms: 3_600_000, phase_ms: 0 } })).toBe('Every hour')
    expect(said({ description: { kind: 'weekly', days: ['Mon'], times: ['18:00'], timezone: ZONE } })).toBe('Mondays at 18:00')
    expect(said({ timezone: 'America/New_York', description: { kind: 'daily', times: ['06:00'], timezone: 'America/New_York' } })).toBe('Every day at 06:00 in New York')
    expect(said({ expression: '0 0 6 1-7 * 1', description: { kind: 'custom' } })).toBe('0 0 6 1-7 * 1')
  })
  it('says the next one by the day, and why there is none', () => {
    const all = read([], [])
    const next = (over: Wire) => nextOf(one(over), all, NOW)
    expect(next({})).toEqual({ word: 'Tomorrow at 06:00', at: at(1, 6) })
    expect(next({ next_at: NOW + 22 * 60_000 }).word).toBe('In 22 min')
    expect(next({ next_at: at(4, 18) }).word).toBe('Sun 18:00')
    expect(next({ enabled: false })).toEqual({ word: 'Paused', at: null })
    expect(next({ ...CODE, enabled: false }).word).toBe('Its worker is away')
    expect(next({ broken: 'x' }).word).toBe('Can’t run')
    expect(next({ next_at: undefined }).word).toBe('Ended')
    expect(next({ next_at: NOW - 1000 }).word).toBe('Now')
  })
  it('says how long ago', () => {
    expect([agoOf(NOW - 5000, NOW), agoOf(at(0, 6), NOW), agoOf(at(-3, 6), NOW)]).toEqual(['just now', '8 h ago', '3 d ago'])
  })
})

describe('the day as a lane', () => {
  it('puts what ran, what is next and what comes later on the clock', () => {
    const lane = laneFor({ next_at: at(0, 18) }, { fires: [at(0, 0), at(0, 6), at(0, 12), at(0, 18)], runs: [{ id: '1', at: at(0, 6), status: 'failed' }] })
    expect(lane.marks.map((m) => [m.x, m.kind])).toEqual([[0, 'ok'], [25, 'failed'], [50, 'ok'], [75, 'next']])
    expect(Math.round(lane.now)).toBe(58)
    expect(lane.label).toBe('Today: 2 passed, 1 failed, next at 18:00')
  })
  it('never says a call of code or of a chat went well unless the engine did (D-139)', () => {
    expect(laneFor(CODE, { fires: [at(0, 6)] })).toMatchObject({ marks: [{ kind: 'sent' }], label: 'Today: 1 called' })
    const last = (run: Wire) => lastOf(one(CODE), known({ started_at: at(0, 6), ...run }), NOW)
    expect(last({ status: 'ok', took_ms: 900 })).toMatchObject({ tone: 'ok', word: 'Passed', at: at(0, 6) })
    expect(last({ status: 'failed', error: 'disk full' })).toMatchObject({ tone: 'failed', word: 'Failed', why: 'disk full' })
    const sent = known({ status: 'sent', started_at: at(0, 6) })
    expect(lastOf(one(CODE), sent, NOW)).toMatchObject({ tone: 'sent', word: 'Not confirmed', at: at(0, 6) })
    expect(lastOf(one({ last: { id: '1', status: 'failed', started_at: at(0, 6), error: 'No answer' } }), sent, NOW)).toEqual({ tone: 'failed', word: 'Failed', at: at(0, 6), why: 'No answer' })
    expect(lastOf(one(), known(null), NOW)).toBeNull()
  })
  it('a run somebody asked for says it started, at once and until it ends (D-185)', () => {
    const pressed = { after: '0', at: NOW }
    const last = (run: Wire | null, asked: typeof pressed | null = pressed, now = NOW) => lastOf(one(CODE), known(run, asked), now)
    // The one there was is not the one asked for; what is not here yet is waited for.
    expect(last({ id: '0', status: 'ok', started_at: at(0, 6) })).toEqual({ tone: 'running', word: 'Started', at: null, why: null })
    expect(lastOf(one(CODE), known(null, { after: null, at: NOW }), NOW)?.word).toBe('Started')
    expect(isAwaited({ rows: [one(CODE)], ...known({ id: '0', status: 'ok', started_at: at(0, 6) }, pressed) }, NOW)).toBe(true)
    const byHand = { status: 'sent', started_at: NOW, scheduled_at: null }
    expect(last(byHand)).toMatchObject({ tone: 'running', word: 'Started', at: NOW })
    expect(last({ ...byHand, status: 'ok' })).toMatchObject({ tone: 'ok', word: 'Passed' })
    expect(last({ ...byHand, status: 'failed', error: 'disk full' })).toMatchObject({ tone: 'failed', word: 'Failed', why: 'disk full' })
    // On time it says the same, and "Not confirmed" only once no answer can come.
    const onTime = { ...byHand, scheduled_at: NOW }
    expect([last(onTime)?.word, last(onTime, null, NOW + 10 * 60_000)?.word]).toEqual(['Started', 'Not confirmed'])
    expect(sentNote(readRuns({ runs: [{ id: '1', ...onTime }] }).runs, NOW)).toBeNull()
    expect(last({ ...onTime, session_id: 's-1' })?.word).toBe('Not confirmed')
    // Nothing says how it ended, for as long as it could have.
    expect(last(byHand, null, NOW + 10 * 60_000)?.word).toBe('Not confirmed')
    expect(last({ id: '0', status: 'ok', started_at: at(0, 6) }, pressed, NOW + 10 * 60_000)?.word).toBe('Passed')
    // A saved one is known by its own log.
    const saved = (over: Wire) => lastOf(one({ last: { id: '0', status: 'ok', started_at: at(0, 6) }, ...over }), known(null, pressed), NOW)?.word
    expect([saved({}), saved({ running_ids: ['1'], running: true }), saved({ last: { id: '1', status: 'failed', started_at: NOW } })]).toEqual(['Started', 'Running', 'Failed'])
  })
  it("a chat's schedule is Last run by its own list of calls, whatever the engine counted", () => {
    const chat = one({ origin: 'chat', owner: { kind: 'chat' }, target: undefined, name: undefined, fires: 0 })
    const list = readRuns({ runs: [{ id: '2', status: 'sent', started_at: at(0, 10) }, { id: '1', status: 'sent', started_at: at(0, 9) }] }).runs
    expect(lastOf(chat, { sent: new Map([[chat.id, list[0]!]]), asked: new Map() }, NOW + 60 * 60_000)).toMatchObject({ word: 'Not confirmed', at: runAt(list[0]!) })
    expect(unsaved({ schedules: [wire({ id: 'mine' }), wire({ id: 'c', origin: 'chat' }), wire({ id: 'w', origin: 'code', internal: true })] })).toEqual(['c'])
    // A worker's housekeeping is read once somebody ran it.
    expect(unsaved({ schedules: [wire({ id: 'w', origin: 'code', internal: true }), wire({ id: 'x', origin: 'code', internal: true })] }, new Map([['w', { after: null, at: NOW }]]))).toEqual(['w'])
  })
  it('is read again when a time of its own passed, or while an answer may come: no event tells of either', () => {
    const all = (next_at: number, run: Wire) => ({ rows: [one({ ...CODE, next_at })], ...known(run) })
    expect(isBehind(all(NOW + 1, { status: 'ok', started_at: NOW - 1000 }), NOW)).toBe(false)
    expect(isBehind(all(NOW - 1, { status: 'ok', started_at: NOW - 1000 }), NOW)).toBe(true)
    expect(isBehind(all(NOW + 1, { status: 'sent', started_at: NOW - 60_000 }), NOW)).toBe(true)
    expect(isBehind(all(NOW + 1, { status: 'sent', started_at: NOW - 3_600_000 }), NOW)).toBe(false)
    // It notified its chat: that is all there is to know of it here.
    expect(isBehind(all(NOW + 1, { status: 'sent', session_id: 's-1', started_at: NOW - 60_000 }), NOW)).toBe(false)
    // The cron worker tells of its own schedules.
    expect(isBehind({ rows: [one({ next_at: NOW - 1 })], ...known(null) }, NOW)).toBe(false)
  })
  it('says what not confirmed means, and where the answer is when it notified a chat', () => {
    const runs = (run: Wire) => readRuns({ runs: [{ id: '1', status: 'sent', ...run }] }).runs
    expect(sentNote(runs({}), NOW)).toContain('may have failed')
    // Asked for a moment ago: it says it started, not that it is not confirmed.
    expect(sentNote(runs({ started_at: NOW }), NOW)).toBeNull()
    expect(sentNote(runs({ session_id: 's-1' }), NOW)).toBe('Each run notifies the chat. How its agent did is in the chat.')
    expect(sentNote(runs({ status: 'ok' }), NOW)).toBeNull()
  })
  it('takes the name of the chat that made it, and the way to it', () => {
    const chat = one({ origin: 'chat', owner: { kind: 'chat' }, target: undefined, name: undefined })
    expect([scheduleName(chat).name, ownerOf(chat).word]).toEqual(['A chat’s schedule', 'A chat'])
    const named = ownedBy(chat, { chat: { activity_id: null, session_id: 's-1', name: 'Build orchestrator' } })
    expect([scheduleName(named).name, ownerOf(named).word, named.owner.sessionId]).toEqual(['Build orchestrator', 'Build orchestrator', 's-1'])
    expect(ownedBy(one(), { chat: { activity_id: null, session_id: 's-1', name: 'x' } })).toEqual(one())
  })
  it('does not claim a run from before the history begins', () => {
    expect(laneFor({}, { fires: [at(0, 6)], known_from: at(0, 9) }).marks[0]?.kind).toBe('sent')
  })
  it('hatches what is paused or cannot run', () => {
    expect(laneFor({ enabled: false }, {})).toMatchObject({ off: true, marks: [], label: 'Paused' })
    expect(laneFor({ broken: 'x' }, {}).label).toBe('Can’t run')
  })
  it('draws ticks for what runs all the time, keeping the failures', () => {
    const lane = laneFor({ per_day: 1440 }, { fires: undefined, band: { every_ms: 60_000, count: 1440, spans: [DAY] }, runs: [{ id: '1', at: at(0, 12), status: 'failed' }] })
    expect(lane.marks.filter((m) => m.kind === 'tick')).toHaveLength(47)
    expect(lane.marks.at(-1)).toMatchObject({ kind: 'failed', x: 50 })
    expect(lane.label).toBe('1440 times today, 1 failed')
  })
  it('is one lane for all the housekeeping', () => {
    const lanes = lanesOf(read([wire({ id: 'a', internal: true }), wire({ id: 'b', internal: true })], [{ id: 'a', fires: [at(0, 6)] }, { id: 'b', fires: [at(0, 6), at(0, 12)] }]), NOW)
    expect(housekeepingLane([...lanes.values()]).marks.map((m) => m.x)).toEqual([25, 50])
  })
})

describe('the list', () => {
  const { rows } = read([wire({ id: 'late', name: 'B' }), wire({ id: 'off', name: 'A', enabled: false, next_at: undefined }), wire({ id: 'soon', name: 'C', next_at: at(0, 15), last: { id: '1', status: 'failed' } }), wire({ id: 'own', internal: true, last: { id: '2', status: 'failed' } })])
  it('puts the next first and what is paused last, and folds the housekeeping apart', () => {
    const split = splitHousekeeping(rows)
    expect(split.internal.map((r) => r.id)).toEqual(['own'])
    expect(sortSchedules(split.rows, 'next').map((r) => r.id)).toEqual(['soon', 'late', 'off'])
    expect(sortSchedules(split.rows, 'name').map((r) => r.id)).toEqual(['off', 'late', 'soon'])
    expect(scheduleCounts(split.rows, known(null), NOW)).toEqual({ total: 3, failed: 1, paused: 1 })
    const failed = readRuns({ runs: [{ id: '1', status: 'failed' }] }).runs[0]!
    expect(scheduleCounts([one(CODE)], { sent: new Map([['r', failed]]), asked: new Map() }, NOW).failed).toBe(1)
    expect(scheduleWords({ total: 1, failed: 0, paused: 0 }).map((w) => `${w.n} ${w.word}`)).toEqual(['1 schedule'])
  })
  it('names it, says what it starts and who owns it', () => {
    expect(doesOf(one()).word).toBe('Write the daily report')
    expect([startsOf(one()), startsOf(one(CODE)), startsOf(one({ target: { function_id: 'workflow::start' } }))]).toEqual(['agent', 'function', 'workflow'])
    expect(doesOf(one({ target: { function_id: 'workflow::start', input: { name: 'Release' } } }))).toEqual({ word: 'Release', mono: false })
    expect(scheduleName(one({ ...CODE, name: undefined }))).toEqual({ name: 'orders::sync', mono: true })
    expect([ownerOf(one()).word, ownerOf(one(CODE)).word, ownerOf(one({ owner: { kind: 'chat', name: 'x' } })).word]).toEqual(['You', 'orders', 'x'])
  })
})

describe('the last runs', () => {
  const runs = readRuns({ runs: [{ id: 'c', status: 'ok', started_at: at(0, 6), took_ms: 1000 }, { id: 'b', status: 'failed', started_at: at(-1, 6), took_ms: 100_000, error: 'No answer' }, { id: 'a', status: 'sent' }] })
  it('draws the oldest first, as tall as it took', () => {
    const bars = barsOf(runs, 14, clock, NOW)
    expect(bars.runs.map((r) => r.id)).toEqual(['b', 'c'])
    expect(bars.seconds).toEqual([100, 1])
    expect(bars.tones).toEqual(['danger', null])
  })
  it('says why one failed, and nothing of one that did not', () => {
    expect(runs.runs.map((r) => whyOf(r, clock))).toEqual([null, 'No answer', null])
  })
  it('finds the workflow run a call started by when it began', () => {
    const run = { startedAt: 1000, tookMs: 500 }
    const w = (id: string, started_at: number) => ({ id, kind: 'workflow.run', started_at })
    expect(runStarted(run, [w('before', 900), w('mine', 1200), w('after', 9000)])?.id).toBe('mine')
    expect(runStarted(run, [w('after', 9000)])).toBeNull()
  })
})

describe('Every…', () => {
  it('writes the rule cron reads, and reads it back into the two pickers', () => {
    expect(expressionOf({ kind: 'days', days: daysOf('0123456'), times: ['06:05'] })).toEqual({ expression: '0 5 6 * * *' })
    expect(expressionOf({ kind: 'days', days: daysOf('01234'), times: ['09:00'] })).toEqual({ expression: '0 0 9 * * Mon-Fri' })
    expect(expressionOf({ kind: 'days', days: [0], times: [''] })).toEqual({ error: 'Choose a time' })
    expect(pickedOf(everyFrom(one(), clock).form)).toEqual({ day: '0123456', time: '06:00' })
    expect(pickedOf(everyFrom(one({ description: { kind: 'weekly', days: ['Mon'], times: ['18:00'], timezone: ZONE } }), clock).form)).toEqual({ day: '0', time: '18:00' })
  })
  it('says in words what the two pickers cannot', () => {
    const { form, timezone } = everyFrom(one({ expression: '0 */15 * * * *', description: { kind: 'every', every_ms: 900_000, phase_ms: 0 } }), clock)
    expect(pickedOf(form)).toBeNull()
    expect(sayForm(form, timezone, ZONE)).toBe('Every 15 minutes')
    expect(sayForm({ kind: 'days', days: [0, 2], times: ['09:00'] }, 'America/New_York', ZONE)).toBe('Every Mon and Wed at 09:00 in New York')
    expect(sayForm({ kind: 'days', days: [0, 2], times: ['09:00'] }, ZONE, ZONE)).toBe('Every Mon and Wed at 09:00')
  })
  it('hears a time inside what is typed, and leaves a plain instruction alone', () => {
    expect(heard('weekdays at 9, summarise open PRs', clock, NOW, [])).toEqual({ form: { kind: 'days', days: [0, 1, 2, 3, 4], times: ['09:00'] }, timezone: ZONE, task: 'summarise open PRs' })
    expect(heard('Fix the release step', clock, NOW, [])).toBeNull()
    expect(heard('weekdays at 9', clock, NOW, [])).toBeNull()
  })
  it('starts the week on the first day it can still run', () => {
    expect(weekOf([at(1, 6), at(2, 6)], clock, NOW).slice(0, 3)).toEqual([{ day: 'Thu', runs: true, next: true }, { day: 'Fri', runs: true, next: false }, { day: 'Sat', runs: false, next: false }])
    expect(weekOf([at(0, 18)], clock, NOW)[0]).toEqual({ day: 'Wed', runs: true, next: true })
  })
  it('sends an agent back whole when its instruction changes', () => {
    const { target } = one({ target: { agent: { prompt: 'a', profile: 'writer', folder: '/x', chat: 'c' } } })
    expect(target?.kind === 'agent' && targetWith(target, 'b')).toEqual({ agent: { prompt: 'b', profile: 'writer', folder: '/x' } })
  })
})
