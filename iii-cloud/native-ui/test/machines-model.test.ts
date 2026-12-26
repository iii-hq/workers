/** The machines before they are drawn: how full, how it grows, and what another size would have done. */

import { describe, expect, it } from 'vitest'
import type { Deployment, Vitals } from '../src/model/api'
import type { LogLine } from '../src/model/logs-lines'
import {
  allOfMemory,
  cpuText,
  fallsText,
  firstOf,
  fullIn,
  fullness,
  groupTitle,
  growthOf,
  isPast,
  lastSaid,
  type Machine,
  moveText,
  readMachines,
  resizeText,
  restartText,
  roomPast,
  roomTrouble,
  sameMachines,
  sizeText,
  spaceTitle,
  talksOf,
  type Used,
  wouldHave,
  wouldText,
} from '../src/model/machines'
import { readStores, storeName } from '../src/model/stores'
import { shortName } from '../src/model/text'
import { built, changeGroup, kept, machinesOf } from './machines'

const MIB = 1024 ** 2
const MIN = 60_000
const T = Date.UTC(2026, 11, 3, 12)
const used = (readings: (number | null)[], falls: number[] = [], limit = 1024): Used => ({
  readings: readings.map((r) => (r === null ? null : r * MIB)),
  from: T,
  every: 5 * MIN,
  falls: falls.map((m) => T + m * MIN),
  limit: limit * MIB,
})
/** From 400 MiB to the top in eleven minutes, six times. */
const saw = used([400, 410, 405, 700, 980, 420, 690, 1000, 410, 700, 990, 400, 680], [20, 31, 42, 53, 64])
/** The same machine, with what was read of it after it last fell. */
const then = (after: number[], live?: number): Used => ({
  ...saw,
  readings: [...saw.readings, ...after.map((n) => n * MIB)],
  ...(live === undefined ? {} : { live: T + live * MIN }),
})
const flat = used([500, 520, 510, 505, 515, 500, 510, 520, 505, 500, 515, 510])
const slope = used([300, 320, 340, 360, 380, 400, 420, 440, 460, 480, 500, 520])

const machines = () =>
  readMachines(machinesOf(built()['cour-prod'], 'd57')) as NonNullable<ReturnType<typeof readMachines>>
const [app, live, own, cron] = machines().groups

describe('the machines', () => {
  it('are read with what they run now and what they are asked to be', () => {
    const b = built()['cour-prod']
    changeGroup(b, 'live', { size: '1x' }, null)
    const m = readMachines(machinesOf(b, 'd57')) as ReturnType<typeof machines>
    expect(m).toMatchObject({ running: true, serves: 'd57', engine: { status: 'ready', version: '0.28.1' } })
    expect(m.groups[1]).toMatchObject({
      title: 'live',
      size: '1x',
      limit: 1024 * MIB,
      replicas: 1,
      change: { state: 'applying', to: '1x' },
      own: false,
    })
    expect(m.groups[2]).toMatchObject({ title: 'iii’s own', own: true, workers: ['http', 'database', 'state'] })
    expect(m.groups[3]).toMatchObject({ title: 'the schedules', cron: true })
    expect(m.sizes).toEqual(['0.25x', '0.5x', '1x', '2x', '4x'])
  })
  it('are nothing where the answer is something else, and have no version from an older iii cloud', () => {
    expect(readMachines({})).toBe(null)
    const old = { ...machines(), version: null }
    expect(sameMachines(old, { ...old })).toBe(true)
    expect(sameMachines(old, { ...old, groups: old.groups.map((g) => ({ ...g, size: '4x' })) })).toBe(false)
    expect(sameMachines(machines(), { ...machines(), version: '2' })).toBe(false)
  })
  it('say sizes as memory and processors, never as a name', () => {
    expect(['0.25x', '0.5x', '4x'].map(sizeText)).toEqual(['500 MiB', '1 GiB', '8 GiB'])
    expect(['0.25x', '4x'].map(cpuText)).toEqual(['0.25 vCPU', '4 vCPU'])
  })
})

describe('how it grows', () => {
  it('is said by how often it falls, or by a line through its last hour', () => {
    expect(Math.round((growthOf(saw) as number) / MIB)).toBe(57)
    expect(Math.round((growthOf(slope) as number) / MIB)).toBe(4)
    expect(growthOf(flat)).toBe(null)
    expect(growthOf(used([500, null, 520]))).toBe(null)
  })
  it('says in how long it is full', () => {
    // The last fall was at 64 minutes, and the last reading ends at 65: eleven minutes after it fell it is there again.
    expect(Math.round((fullIn(saw) as number) / MIN)).toBe(10)
    // It is due, and a little late.
    for (const late of [
      [900, 1000],
      [900, 1000, 1010],
    ])
      expect(fullIn(then(late))).toBeLessThan(1)
    expect(Math.round((fullIn(slope) as number) / MIN)).toBe(126)
    // What wasn’t read after it took no time off.
    expect(fullIn({ ...saw, readings: [...saw.readings, null, null] })).toBe(fullIn(saw))
    expect(fullIn(flat)).toBe(null)
  })
  it('is of now: what filled up and is level since doesn’t grow', () => {
    // 26 minutes after it last fell, and it took eleven each time.
    const level = then([410, 402, 406, 409, 401])
    expect([isPast(level), growthOf(level), fullIn(level)]).toEqual([true, null, null])
    expect([isPast(saw), isPast(flat), isPast(used([400, 990, 420], [6]))]).toEqual([false, false, false])
    // Another version serves: at once, for what fell was the one before.
    expect([isPast(then([], 65)), fullIn(then([], 65)), isPast(then([], 63))]).toEqual([true, null, false])
  })
  it('goes on by its own line where it fills slower than it did', () => {
    const slower = then([410, 440, 470, 500, 530, 560, 590, 620], 66)
    expect([isPast(slower), Math.round((growthOf(slower) as number) / MIB)]).toEqual([true, 6])
    expect(Math.round((fullIn(slower) as number) / MIN)).toBe(67)
    expect(roomTrouble(live, slower, [])).toBe('tracker’s machine is full in 1 h 7 min')
  })
  it('takes nothing of before it fell once, or another version came, for a line', () => {
    const climb = [300, 380, 460, 540, 620, 700, 780, 860, 940, 1010]
    expect(growthOf(used([...climb, 400, 402, 398, 401, 400, 402], [50]))).toBe(null)
    expect(growthOf({ ...used([...climb, 400, 402, 398]), live: T + 50 * MIN })).toBe(null)
    expect(growthOf(used(climb))).not.toBe(null)
  })
})

describe('another size', () => {
  it('would fall as often as the same growth fills it', () => {
    expect(wouldHave(saw, 2048 * MIB)).toEqual({ kind: 'falls', times: 1 })
    expect(wouldText(saw, '1x')).toBe(
      'With 2 GiB it would have been about 1 time instead of 5. It helps, and doesn’t mend what grows.',
    )
    expect(wouldText(saw, '4x')).toBe('With 8 GiB it would have held these hours. It still grows.')
    expect(wouldText(saw, '0.25x')).toMatch(/about 31 times instead of 5\.$/)
    expect(wouldText(used([600, 700, 650], [2]), '0.25x')).toBe('It begins with more than 500 MiB: it wouldn’t start.')
  })
  it('would hold what never filled it, or stop what used more', () => {
    expect(wouldText(flat, '1x')).toBe('The most it used would be 25% of 2 GiB.')
    expect(wouldText(slope, '1x')).toBe('The most it used would be 25% of 2 GiB. It still grows.')
    expect(wouldText(used([400, 600, 610, 400, 550, 420]), '0.25x')).toBe(
      'It used more than 500 MiB 2 times in these hours: it would have been stopped.',
    )
    expect(wouldText(used([null, null]), '1x')).toBe(null)
  })
})

describe('what the page says first', () => {
  const vitals = (detail: string): Vitals => ({
    at: T,
    status: 'degraded',
    engine: 'ready',
    workers: [],
    events: saw.falls.map((at) => ({ at, type: 'crashloop', group: 'live', worker: 'tracker', detail })),
  })
  it('is the room that fills', () => {
    const of = (m: Machine) => (m.name === 'live' ? saw : m.name === 'app' ? flat : null)
    expect(firstOf(machines().groups, of, ['tracker'])?.name).toBe('live')
    expect(roomTrouble(live, saw, ['tracker'])).toBe('tracker’s machine keeps filling up')
    expect(roomTrouble(live, flat, ['tracker'])).toBe('tracker keeps restarting')
    expect(roomTrouble(live, slope, [])).toBe('tracker’s machine is full in 2 h 6 min')
    expect(roomTrouble(app, flat, [])).toBe(null)
    expect(roomTrouble(app, used([950, 960]), [])).toBe('The machine of api and notify is nearly full')
    expect(roomTrouble({ ...app, change: { state: 'failed', to: '4x' } }, flat, [])).toBe(
      'The machine of api and notify didn’t take 8 GiB',
    )
    expect(roomTrouble({ ...app, waits: true }, flat, [])).toBe('api and notify wait for a machine')
  })
  it('says of what is over that it was, how often, and until when', () => {
    const past = then([410, 402, 406, 409, 401])
    const d = (number: number, min: number) =>
      ({ number, status: 'ready', finishedAt: T + min * MIN }) as unknown as Deployment
    const all = [d(59, 80), d(58, 66), d(57, -4)]
    const memory = vitals('out of memory')
    expect(roomTrouble(live, past, [])).toBe(null)
    expect(roomPast(live, past, memory, all)).toBe('tracker’s machine filled up 5 times, until #58')
    expect(roomPast(live, past, vitals('exit code 1'), all)).toBe('tracker’s machine restarted 5 times, until #58')
    expect(roomPast(live, past, memory, all.slice(2))).toBe(
      'tracker’s machine filled up 5 times, the last time 26 minutes ago',
    )
    expect(roomPast(live, { ...past, falls: past.falls.slice(-1), live: T + 66 * MIN }, memory, all)).toBe(
      'tracker’s machine filled up once, until #58',
    )
    expect([roomPast(live, saw, memory, all), roomPast(app, flat, null, all)]).toEqual([null, null])
    expect(fallsText(past, memory, live, all)).toBe('Since #57 went live, until #58, all out of memory')
    // What grows now is looked at before what is over.
    const of = (m: Machine) => (m.name === 'live' ? past : m.name === 'app' ? slope : null)
    expect(firstOf(machines().groups, of, [])?.name).toBe('app')
    // What another size would have done is told of those hours, and not of now.
    expect([wouldText(past, '1x'), wouldText(past, '4x')]).toEqual([
      'With 2 GiB it would have been about 1 time instead of 5.',
      'With 8 GiB it would have held these hours.',
    ])
  })
  it('doesn’t count the time to a full machine from readings that are old', () => {
    expect(roomTrouble(live, slope, [], true)).toBe(null)
    const nearly = used([300, 340, 380, 420, 460, 500, 560, 640, 720, 800, 880, 1020])
    expect(roomTrouble(live, nearly, [])).toBe('tracker’s machine is full any moment')
    expect(roomTrouble(live, nearly, [], true)).toBe('tracker’s machine is nearly full')
  })
  it('says that every room has space only when every one was read', () => {
    const say = (unread: readonly string[], reading = false, groups = machines().groups) =>
      spaceTitle(groups, (m) => (unread.includes(m.name) ? null : flat), reading)
    const all = machines().groups.map((g) => g.name)
    expect(say([])).toBe('Every room has space')
    expect(say(all)).toBe('How full it is can’t be read')
    expect(say(all, true)).toBe('Reading how full it is…')
    expect(say(['live'])).toBe('How full tracker’s machine is can’t be read')
    expect(say(['app'])).toBe('How full the machine of api and notify is can’t be read')
    expect(say(['app', 'live'])).toBe('How full 2 of 4 machines are can’t be read')
    // A machine that stopped telling it isn’t known either.
    expect(spaceTitle([live], () => used([500, 510, null, null]), false)).toBe('How full it is can’t be read')
    // One that is only there from the next deploy on has nothing to read.
    expect(say(['live'], false, [app, { ...live, later: true }])).toBe('Every room has space')
    expect(say([], false, [{ ...live, later: true }])).toBe('They start with the next deploy')
    expect(say([], false, [])).toBe('No worker in here')
  })
  it('is how one group did', () => {
    expect(groupTitle(live, saw)).toBe('5 restarts in 44 minutes')
    expect(groupTitle(app, flat)).toBe('At most 51% full')
    expect(groupTitle(app, null)).toBe('Nothing was read of it')
    expect(groupTitle({ ...app, later: true }, null)).toBe('It starts with the next deploy')
    expect(allOfMemory(vitals('exit code 137'), 'live', T)).toBe(true)
    expect(allOfMemory(vitals('exit code 1'), 'live', T)).toBe(false)
    const d = [{ number: 57, status: 'ready', finishedAt: T } as unknown as Deployment]
    expect(fallsText(saw, vitals('out of memory'), live, d)).toBe('Since #57 went live, all out of memory')
    expect(fallsText(saw, vitals('exit code 1'), live, d)).toBe('Since #57 went live')
    expect(fallsText(flat, null, app, d)).toBe(null)
  })
  it('is how full it is, now or then', () => {
    expect(fullness(used([100, 512, null]), null)).toBe(0.5)
    expect(fullness(used([100, 512, null]), T)).toBe(100 / 1024)
    expect(fullness(used([null, null]), null)).toBe(null)
  })
  it('says what a restart, a size and a move do', () => {
    expect(restartText(live)).toBe('tracker starts again, with what it keeps in memory lost.')
    expect(restartText(app)).toBe('api and notify start again, with what they keep in memory lost.')
    expect(restartText(cron)).toContain('For some seconds')
    expect(restartText({ ...app, cron: true })).toBe('It stops before it starts again, so that no schedule runs twice.')
    expect(restartText(own)).toContain('by themselves')
    expect(resizeText(57)).toContain('#57 takes it at once, without a restart.')
    expect(moveText('tracker', live, app)).toBe(
      'tracker is in app from the next deploy on. live has nobody left then, and goes away. Until then nothing changes.',
    )
    expect(moveText('notify', app, live)).not.toContain('goes away')
  })
})

describe('who talks to whom', () => {
  const line = (at: number, who: string, trace: string | null, level: LogLine['level'] = 'info', text = 'x') =>
    ({ at, who, trace, level, text }) as unknown as LogLine
  const lines = [
    line(1, 'api', 'a'),
    line(2, 'tracker', 'a', 'error', 'full'),
    line(3, 'api', 'b'),
    line(4, 'tracker', 'b', 'info', 'kept'),
    line(5, 'state', 'b'),
    line(6, 'notify', null),
    line(7, 'tracker', 'c', 'info', 'kept'),
  ]
  it('is who wrote for the same request', () => {
    expect(talksOf(lines, 'tracker')).toEqual([
      { who: 'api', requests: 2, failed: 1 },
      { who: 'state', requests: 1, failed: 0 },
    ])
    expect(talksOf(lines, 'notify')).toEqual([])
  })
  it('and what it said last, each thing once', () => {
    expect(lastSaid(lines, 'tracker', 3).map((l) => l.at)).toEqual([7, 2])
  })
})

describe('what is kept', () => {
  it('says what was read, and nothing where it wasn’t', () => {
    const all = readStores({ resources: kept('2026-12-03T18:10:00Z') }, 'cour-prod') ?? []
    expect(all[0]).toMatchObject({
      kind: 'database',
      usedBy: ['api', 'database'],
      read: { sessions: 11, login: { open: 9, limit: 20 } },
    })
    expect(all[1]).toMatchObject({ kind: 'state', read: null, memory: 128 * MIB })
    expect(all.map((s) => storeName(s, all))).toEqual(['Postgres', 'Redis'])
    expect(storeName(all[0], [all[0], { ...all[0], alias: 'reports' }])).toBe('Postgres main')
    expect(readStores({}, 'cour-prod')).toBe(null)
  })
})

describe('a name that is too long for a chip', () => {
  it('is cut in the middle, and never where it fits', () => {
    expect(shortName('tracker')).toBe('tracker')
    const cut = shortName('a-worker-that-somebody-named-in-a-hurry-1', 24)
    expect(cut.startsWith('a-worker')).toBe(true)
    expect(cut.length).toBeLessThanOrEqual(24)
    expect(cut.endsWith('hurry-1')).toBe(true)
  })
})
