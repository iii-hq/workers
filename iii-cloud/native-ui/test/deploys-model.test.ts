/** How the versions of an environment read as a history, and what a version says of itself. */
import { describe, expect, it } from 'vitest'
import { type Bars, type Deployment, type Line, readDeployment, readStats } from '../src/model/api'
import {
  around,
  canCancel,
  clock,
  countOf,
  cutOf,
  doneOf,
  fewer,
  laidOut,
  lastWords,
  numberAt,
  patchOf,
  servedFor,
  slotsOf,
  spoken,
  spotIn,
  stepHeard,
  stepsOf,
  type Turn,
  turnsOf,
  unsaidOf,
  usualOf,
} from '../src/model/deploys'
import { backTo, beforeIt, wayBack } from '../src/model/versions'
import { failedTitle, reasonOf } from '../src/model/words'
import { at, deployment, HOUR, type Json, MINUTE, NOW, world } from './world'

const read = (raw: Json): Deployment => readDeployment(raw) as Deployment
const all = (env: string, change: (all: Json[]) => void = () => undefined): Deployment[] => {
  const raw = world().deployments[env]
  change(raw)
  return raw.map(read).sort((a, b) => b.number - a.number)
}
const one = (list: readonly Deployment[], n: number) => list.find((d) => d.number === n) as Deployment
const ship = (n: number, more: Partial<Parameters<typeof deployment>[0]> = {}) =>
  deployment({ n, env: 'e', asked: NOW - n * HOUR, took: 60, by: 'Ana', sha: `s${n}`, message: `M${n}`, ...more })

describe('the history', () => {
  it('knows how long each served, what serves, and which one fixed a failure', () => {
    const turns = turnsOf(all('shop-prod'))
    const t = (n: number) => turns.find((x) => x.d.number === n) as (typeof turns)[0]
    expect([214, 212, 209, 208].map((n) => t(n).went)).toEqual(['coming', 'live', 'failed', 'past'])
    expect(t(209).fixedBy?.number).toBe(212)
    // From the moment it was live to the moment the next one was, whatever failed between them.
    expect(servedFor(t(208), NOW)).toBe(at(-1, 16, 20) + 236_000 - (at(-2, 17, 30) + 228_000))
    expect(servedFor(t(209), NOW)).toBeNull()
    expect(servedFor(t(212), NOW)).toBe(NOW - at(-1, 16, 20) - 236_000)
  })
  it('gives a version that went back its own turn, and the one it went back to two', () => {
    const list = [
      read(ship(3, { asked: NOW - HOUR, more: { type: 'rollback', rollback_of: 'dep-e-1' }, current: true })),
      read(ship(2, { asked: NOW - 2 * HOUR })),
      read(ship(1, { asked: NOW - 3 * HOUR })),
    ]
    const turns = turnsOf(list)
    expect(turns.map((t) => servedFor(t, NOW))).toEqual([HOUR - MINUTE, HOUR, HOUR])
  })
  it('says never for one canceled, and for one another took the place of', () => {
    expect(
      turnsOf([read(ship(2, { status: 'canceled' })), read(ship(1, { status: 'replaced' }))]).map((t) => t.went),
    ).toEqual(['never', 'never'])
  })
  it('says nothing of the requests of a stretch older than what was counted, or shorter than a bar', () => {
    const b = { from: NOW - 4 * HOUR, every: HOUR, asOf: NOW, requests: [10, 20, 30, 40], errors: [0, 1, 2, 3] }
    const bars = b as unknown as Bars
    expect(cutOf(bars, NOW - 3 * HOUR, NOW)).toMatchObject({ from: NOW - 3 * HOUR, requests: [20, 30, 40] })
    // A bar two versions share is nobody's, however long each had of it.
    for (const less of [MINUTE, 20 * MINUTE, 40 * MINUTE, 59 * MINUTE])
      expect(cutOf(bars, NOW - 3 * HOUR - less, NOW - 2 * HOUR + less)).toMatchObject({
        from: NOW - 3 * HOUR,
        requests: [20],
      })
    expect(cutOf(bars, NOW - 3 * HOUR + 20 * MINUTE, NOW - HOUR - 20 * MINUTE)).toBeNull()
    expect(cutOf(bars, NOW - 5 * HOUR, NOW)).toBeNull()
    expect(cutOf(bars, NOW - 3 * HOUR, NOW - 3 * HOUR + MINUTE)).toBeNull()
    expect(cutOf({ ...bars, asOf: null } as Bars, NOW - 3 * HOUR, NOW)).toBeNull()
  })
  it('leaves the bar that still fills to the version that serves, and to no other', () => {
    const b = { from: NOW - 2 * HOUR, every: HOUR, asOf: NOW - 50 * MINUTE, requests: [10, 20], errors: [0, 9] }
    const bars = b as unknown as Bars
    expect(cutOf(bars, NOW - 110 * MINUTE, null)).toMatchObject({ from: NOW - HOUR, requests: [20] })
    expect(cutOf(bars, NOW - 2 * HOUR, NOW - 40 * MINUTE)).toMatchObject({ requests: [10] })
    // It went live after they were read: nothing of it was counted.
    expect(cutOf(bars, NOW + MINUTE, null)).toBeNull()
    // Counted for ten minutes of it so far.
    expect(countOf(cutOf(bars, NOW - HOUR, null), 15 * MINUTE)).toEqual({ requests: 20, errors: 9, ms: 10 * MINUTE })
  })
  it('gives no number where none came, or of too little of its time', () => {
    const b = { from: NOW - 2 * HOUR, every: HOUR, asOf: NOW, requests: [10, 0], errors: [0, 0] }
    const bars = b as unknown as Bars
    expect(countOf(null, HOUR)).toBeNull()
    expect(countOf(cutOf(bars, NOW - HOUR, null), HOUR)).toBeNull()
    expect(countOf(cutOf(bars, NOW - 2 * HOUR, NOW - HOUR), 2 * HOUR)).toMatchObject({ requests: 10 })
    expect(countOf(cutOf(bars, NOW - 2 * HOUR, NOW - HOUR), 2 * HOUR + 1)).toBeNull()
  })
  it('says why there is none', () => {
    const b = { from: NOW - 2 * HOUR, every: HOUR, asOf: NOW, requests: [10, 0], errors: [0, 0] }
    const bars = b as unknown as Bars
    const of = (from: number, until: number | null) => ({ from, until }) as Turn
    const [old, brief, young, idle] = [
      ...[of(NOW - 9 * HOUR, NOW - HOUR), of(NOW - 90 * MINUTE, NOW - 70 * MINUTE)],
      ...[of(NOW - 10 * MINUTE, null), of(NOW - HOUR, null)],
    ]
    expect([old, brief, young, idle].map((t) => unsaidOf(t, [bars]))).toEqual([
      'Its requests aren’t counted any more',
      'Its requests can’t be told apart',
      'Its requests can’t be told apart yet',
      'No requests were counted',
    ])
    // Not all is read yet, or nothing was ever counted.
    expect(unsaidOf(old, [bars, null])).toBeNull()
    expect(unsaidOf(idle, [{ ...bars, asOf: null } as Bars])).toBe('No requests were counted')
  })
  it('joins bars that would be too thin, and loses no request', () => {
    const b = { from: 0, every: HOUR, asOf: NOW, requests: [1, 2, 3, 4, 5], errors: [0, 0, 1, 0, 2] }
    const bars = b as unknown as Bars
    expect(fewer(bars, 5)).toBe(bars)
    expect(fewer(bars, 3)).toMatchObject({ every: 2 * HOUR, requests: [3, 7, 5], errors: [0, 1, 2] })
  })
  it('puts one on its way in the week of now only, and two of one hour side by side', () => {
    const turns = turnsOf([
      read(ship(3, { asked: NOW - MINUTE, took: undefined, status: 'in_progress', stage: 1 })),
      read(ship(2, { asked: NOW - 50 * HOUR })),
      read(ship(1, { asked: NOW - 50 * HOUR - 5 * MINUTE })),
    ])
    const week = 7 * 24 * HOUR
    const before = slotsOf(turns, NOW - 2 * week, NOW - week, 84, NOW)
    expect(before.filter((x) => x)).toEqual([])
    const now = slotsOf(turns, NOW - week, NOW, 84, NOW).flatMap((t, i) => (t ? [[t.d.number, i]] : []))
    expect(now).toEqual([
      [1, 58],
      [2, 59],
      [3, 83],
    ])
  })
  it('writes a number beside another version’s bar, over the requests, and inside the week', () => {
    const slots = Array.from({ length: 84 }, (_, i) => ([0, 40, 42, 83].includes(i) ? i : null))
    const under = slots.map((_, i) => (i === 38 ? 30 : i === 44 ? 20 : 5))
    expect(numberAt(slots, 40, under)).toEqual({ left: true, over: 30, free: true })
    expect(numberAt(slots, 42, under)).toEqual({ left: false, over: 20, free: true })
    // The first has no room at its left, nor the last at its right.
    expect(numberAt(slots, 0, under)).toEqual({ left: false, over: 5, free: true })
    expect(numberAt(slots, 83, under)).toEqual({ left: true, over: 5, free: true })
    expect(numberAt(slots, 40, [])).toEqual({ left: true, over: 0, free: true })
    // Three in a row: the one in the middle has no place of its own.
    const row = slots.map((_, i) => ([40, 41, 42].includes(i) ? i : null))
    expect([40, 41, 42].map((i) => numberAt(row, i, []).free)).toEqual([true, false, true])
  })
  it('names the worker that said a line, once, and nobody for the build itself', () => {
    expect(spoken({ worker: 'site', text: '187 modules' })).toBe('site 187 modules')
    expect(spoken({ worker: 'site', text: 'site left, exit code 1' })).toBe('site left, exit code 1')
    expect(spoken({ worker: 'the build', text: 'api, checkout built' })).toBe('api, checkout built')
    expect(spoken({ worker: null, text: 'ready' })).toBe('ready')
  })
  it('has no usual time from one version alone, nor from versions that went back', () => {
    const back = (n: number) => read(ship(n, { took: 20, more: { type: 'rollback' } }))
    const list = [read(ship(9, { took: undefined, status: 'in_progress' })), back(8), back(7), read(ship(6))]
    expect(usualOf(list, list[0])).toBeNull()
    expect(usualOf([...list, read(ship(5, { took: 90 }))], list[0])).toBe(60_000)
  })
  it('reads iii cloud’s count, and none where there was nothing to count', () => {
    const summary = {
      counts: { ready: 11, failed: 3 },
      failed_at: { build: 3, workers: 0 },
      duration: { count: 11, median_seconds: 239, p90_seconds: 268 },
      recovery: null,
    }
    expect(readStats({ summary })).toEqual({
      live: 11,
      failed: 3,
      failedAt: [{ stage: 'build', count: 3 }],
      usual: 239_000,
      fixedIn: null,
    })
    expect(
      readStats({ summary: { counts: { ready: 2, failed: 0 }, duration: null, recovery: null } })?.usual,
    ).toBeNull()
    // How many failed isn't there: nothing says that none did.
    expect(readStats({ summary: { counts: { ready: 2, failed: null } } })).toBeNull()
    expect(readStats({ summary: { counts: {} } })).toBeNull()
    expect(readStats({})).toBeNull()
  })
})

describe('going back', () => {
  it('is to any version that went live before the one serving, and to no other', () => {
    const list = all('cour-prod')
    expect(backTo(list).map((d) => d.number)).toEqual([56, 54, 53, 52, 50, 47, 46, 44])
    expect(wayBack(list)?.target.number).toBe(56)
    expect(wayBack(list, 'dep-cour-prod-53')?.target.number).toBe(53)
    expect(wayBack(list, 'dep-cour-prod-49')).toBeNull()
  })
  it('waits while another is on its way or waits for an answer', () => {
    expect(wayBack(all('shop-prod'), 'dep-shop-prod-208')).toBeNull()
    expect(wayBack(all('supp-prod'))).toBeNull()
  })
  it('compares a version with the one that served when it was made', () => {
    const list = all('shop-prod')
    expect(beforeIt(list, one(list, 212))?.number).toBe(208)
    expect(beforeIt(list, one(list, 209))?.number).toBe(208)
    expect(beforeIt(list, one(list, 178))).toBeNull()
  })
})

describe('one on its way', () => {
  const list = all('shop-prod')
  const steps = stepsOf(one(list, 214), list)
  it('has its stages in words, each with what it took and what it usually takes', () => {
    expect(steps.map((s) => s.title)).toEqual([
      'Validation',
      'Build',
      'Resources',
      'Config and secrets',
      'Workers',
      'Address',
    ])
    expect(steps[4]).toMatchObject({ status: 'running', detail: '3 of 5', took: null })
    expect(clock(steps[1].took ?? 0)).toBe('1:46')
    expect(steps[5].usual).toBeGreaterThan(10_000)
  })
  it('is one sentence a stage for who doesn’t see its blocks', () => {
    expect(steps.map((s) => stepHeard(s, s.detail))).toEqual([
      expect.stringMatching(/^Validation, done in \d+ seconds$/),
      'Build, done in 1 minute',
      expect.stringMatching(/^Resources, done in /),
      expect.stringMatching(/^Config and secrets, done in /),
      expect.stringMatching(/^Workers, being made, 3 of 5, usually /),
      expect.stringMatching(/^Address, to come, usually /),
    ])
  })
  it('fills a stage by its count, else by the clock, and never whole before it is done', () => {
    expect(steps.map((s) => doneOf(s, NOW))).toEqual([1, 1, 1, 1, 0.6, 0])
    const timed = { ...steps[4], detail: null, usual: MINUTE }
    expect(doneOf({ ...timed, startedAt: NOW - 30_000 }, NOW)).toBe(0.5)
    expect(doneOf({ ...timed, startedAt: NOW - HOUR }, NOW)).toBe(0.95)
    expect(doneOf({ ...timed, usual: null }, NOW)).toBe(0.5)
  })
  it('lies on one line from its first stage, the ones to come after what is running', () => {
    const lanes = laidOut(steps, NOW)
    expect(lanes[0].from).toBe(0)
    expect(lanes[4].to).toBe(NOW - at(0, 15, 9, 5))
    expect(lanes[5].from).toBeGreaterThanOrEqual(lanes[4].to)
    expect(laidOut([], NOW)).toEqual([])
  })
  it('can be stopped until its address moves', () => {
    expect(canCancel(one(list, 214))).toBe(true)
    expect(canCancel(one(list, 212))).toBe(false)
    expect(canCancel(read(ship(9, { took: undefined, status: 'in_progress', stage: 5 })))).toBe(false)
    expect(canCancel(read(ship(9, { took: undefined, status: 'queued' })))).toBe(true)
  })
})

describe('one that failed', () => {
  const line = (text: string, level: Line['level'] = 'error', second = 0): Line =>
    ({ at: NOW + second * 1000, level, worker: 'site', text }) as Line
  it('finds the place the log names among the files that changed', () => {
    const files = ['checkout/address.ts', 'site/src/address.tsx']
    const said = "src/address.tsx:41:6 TS2741: Property 'city' is missing"
    expect(spotIn([line(said)], files)).toEqual({
      file: 'site/src/address.tsx',
      line: 41,
      says: "TS2741: Property 'city' is missing",
    })
    expect(spotIn([line('./src/address.tsx(41,6): error TS2741: No')], files)?.line).toBe(41)
    // A line that isn't an error, a file that didn't change, a version number that looks like a place.
    expect(spotIn([line(said, 'info')], files)).toBeNull()
    expect(spotIn([line('node_modules/x/index.js:2:1 boom')], files)).toBeNull()
    expect(spotIn([line('left at 10.0.0.1:8080')], files)).toBeNull()
    expect(spotIn([line('src/address.tsx:9 later', 'error', 5), line('src/address.tsx:3 first')], files)?.line).toBe(3)
  })
  it('shows the lines around it, as they are numbered, at both ends of a file too', () => {
    const text = Array.from({ length: 10 }, (_, i) => `l${i + 1}`).join('\n')
    expect(around(text, 5, 1)).toEqual({ text: 'l4\nl5\nl6', from: 4 })
    expect(around(text, 1, 2)).toEqual({ text: 'l1\nl2\nl3', from: 1 })
    expect(around(text, 10, 2)?.text).toBe('l8\nl9\nl10')
    expect(around(text, 11)).toBeNull()
  })
  it('keeps the end of the log, oldest first', () => {
    expect(lastWords([line('c', 'info', 3), line('b', 'info', 2), line('a', 'info', 1)], 2).map((l) => l.text)).toEqual(
      ['b', 'c'],
    )
  })
  const failed = (error: Json) => read(ship(1, { status: 'failed', stage: 1, more: { error } }))
  it('says what failed in words, and iii cloud’s reason once', () => {
    const d = failed({ stage: 'workers', worker: 'billing', code: 'X', hint: 'billing left.', action: 'Look at it.' })
    expect([failedTitle(d), reasonOf(d)]).toEqual(['billing didn’t start', 'billing left. Look at it.'])
    const same = failed({ stage: 'build', worker: 'site', code: 'X', hint: 'site did not build.', action: null })
    expect([failedTitle(same), reasonOf(same)]).toEqual(['site didn’t build', null])
  })
  it('says nothing of what is paid, and sends nobody to a website', () => {
    const paid = failed({
      stage: 'resources',
      worker: null,
      code: 'PLAN_LIMIT',
      hint: 'Upgrade your plan.',
      action: 'Pay',
    })
    expect(reasonOf(paid)).toBe('Ask an owner of the team.')
    const away = failed({
      stage: 'config_secrets',
      worker: null,
      code: 'X',
      hint: 'A value is missing.',
      action: 'Open https://cloud.example/acme to set it.',
    })
    expect(reasonOf(away)).toBe('A value is missing.')
  })
})

describe('what changed in a file', () => {
  it('is a patch with the numbers of each version', () => {
    const p = patchOf('a\nb\nc\nd', 'a\nB\nc\nd\ne', 1)
    expect(p.text.split('\n')).toEqual([' a', '-b', '+B', ' c', ' d', '+e'])
    expect(p.numbers).toEqual([1, 2, 2, 3, 4, 5])
    expect([p.added, p.removed, p.cut]).toEqual([2, 1, false])
  })
  it('leaves out what is the same and far away, and says where', () => {
    const lines = Array.from({ length: 40 }, (_, i) => `l${i}`)
    const after = [...lines]
    after[5] = 'x'
    after[30] = 'y'
    const p = patchOf(lines.join('\n'), after.join('\n'), 1)
    expect(p.text.split('\n')).toEqual([' l4', '-l5', '+x', ' l6', ' ⋯', ' l29', '-l30', '+y', ' l31'])
    expect(p.numbers[4]).toBeNull()
  })
  it('is one block for a file written anew, and stops where it is too long', () => {
    const long = (c: string) => Array.from({ length: 5000 }, (_, i) => `${c}${i}`).join('\n')
    const from = Date.now()
    const p = patchOf(long('a'), long('b'))
    expect(Date.now() - from).toBeLessThan(200)
    expect([p.cut, p.added, p.removed, p.text.split('\n').length]).toEqual([true, 5000, 5000, 240])
  })
  it('is nothing for the same text', () => {
    expect(patchOf('a\nb', 'a\nb')).toMatchObject({ text: '', added: 0, removed: 0 })
  })
})
