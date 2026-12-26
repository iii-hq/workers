/** The week: what is kept of each deployment, when iii cloud is asked again, what it says and where the bars stand. */
import { describe, expect, it } from 'vitest'
import { type Deployment, type Env, readDeployment } from '../src/model/api'
import {
  askSince,
  joined,
  keptOf,
  laid,
  newestOf,
  readKept,
  type Sent,
  sentOf,
  tallOf,
  WEEK,
  weekOf,
} from '../src/model/week'
import { at, deployment, HOUR, MINUTE, NOW, type Ship } from './world'

const FROM = NOW - WEEK
const ship = (n: number, more: Partial<Ship> = {}): Deployment =>
  readDeployment(
    deployment({ n, env: 'e', asked: NOW - n * HOUR, took: 60, by: 'Ana', sha: `s${n}`, message: `M${n}`, ...more }),
  ) as Deployment
const sent = (n: number, ago: number, more: Partial<Sent> = {}): Sent => ({
  n,
  at: NOW - ago,
  took: 3 * MINUTE,
  status: 'ready',
  ...more,
})
const env = (id: string, more: Partial<Env> = {}) =>
  ({ id, name: 'production', projectId: id, latest: null, current: null, ...more }) as Env

describe('what is kept', () => {
  it('is a number, a time, how long it took and how it ended', () => {
    expect(sentOf(ship(3))).toEqual({ n: 3, at: NOW - 3 * HOUR, took: 60_000, status: 'ready' })
    expect(sentOf(ship(3, { took: undefined, status: 'in_progress' })).took).toBeNull()
  })

  it('comes back from the device as it went there, and small: a thousand in a week fit in one value', () => {
    const all = { a: [sent(2, HOUR), sent(1, 2 * HOUR, { took: null, status: 'needs_action' })] }
    expect(readKept(JSON.parse(JSON.stringify(keptOf(all))))).toEqual(all)
    const many = Array.from({ length: 1000 }, (_, i) => sent(i + 1, i * MINUTE))
    expect(JSON.stringify(keptOf({ a: many })).length).toBeLessThan(65_536)
  })

  it('is nothing where the device holds anything else', () => {
    for (const raw of [null, 'x', [1], { a: 'x' }, { a: [[1], ['1', 2, 3, 'ready'], [1, 2, 3], null] }])
      expect(Object.values(readKept(raw)).flat()).toEqual([])
  })

  it('takes the newer word on each, newest first, and lets go of what is older than the week', () => {
    const before = [sent(2, HOUR, { took: null, status: 'in_progress' }), sent(1, WEEK + 1)]
    expect(joined(before, [sent(3, 0), sent(2, HOUR)], FROM).map((s) => [s.n, s.status])).toEqual([
      [3, 'ready'],
      [2, 'ready'],
    ])
  })
})

describe('when iii cloud is asked', () => {
  const kept = [sent(5, HOUR), sent(4, 3 * HOUR)]
  it('isn’t, where nothing newer went up and all of it is over', () => {
    expect(askSince(kept, ship(5, { asked: NOW - HOUR }), FROM)).toBeNull()
    expect(askSince([], null, FROM)).toBeNull()
    expect(askSince([], ship(1, { asked: FROM - 1 }), FROM)).toBeNull()
  })

  it('is, for all of the week, where nothing is known', () => {
    expect(askSince([], ship(5, { asked: NOW - HOUR }), FROM)).toBe(FROM)
  })

  it('is, from the newest known, where something went up after it', () => {
    expect(askSince(kept, ship(6, { asked: NOW }), FROM)).toBe(NOW - HOUR)
  })

  it('is, from the oldest that isn’t over', () => {
    const open = [sent(5, HOUR), sent(4, 3 * HOUR, { took: null, status: 'needs_action' })]
    expect(askSince(open, ship(5, { asked: NOW - HOUR }), FROM)).toBe(NOW - 3 * HOUR)
  })

  it('knows the newest of an environment by what serves too', () => {
    expect(newestOf(env('a', { latest: null, current: ship(5) }))?.number).toBe(5)
    expect(newestOf(env('a', { latest: ship(6), current: ship(5) }))?.number).toBe(6)
    expect(newestOf(env('a'))).toBeNull()
  })
})

describe('what the week says', () => {
  const a = env('a')
  const b = env('b')
  const failed = (n: number, ago: number) => sent(n, ago, { status: 'failed' })

  it('counts what went live and what failed, each by its own environment', () => {
    const told = weekOf([
      { env: a, sent: [sent(3, HOUR), failed(2, 2 * HOUR), sent(1, 5 * HOUR)] },
      { env: b, sent: [sent(8, 3 * HOUR)] },
    ])
    expect(told.title).toBe('3 went live')
    expect(told.detail).toBe('1 failed, another went live within a day.')
    expect(told.bars.map((x) => [x.env.id, x.sent.n, x.went])).toEqual([
      ['a', 1, 'live'],
      ['b', 8, 'live'],
      ['a', 2, 'failed'],
      ['a', 3, 'live'],
    ])
  })

  it('says what went live after what failed, of the same environment, and never that it was fixed by it', () => {
    const say = (...of: Parameters<typeof weekOf>[0][number][]) => weekOf(of).detail
    // Of what couldn’t be read it says neither that none failed nor that nothing went live.
    const some = (sent: Sent[]) => weekOf([{ env: env('x'), sent }], true)
    expect(some([sent(1, HOUR)])).toMatchObject({ title: 'At least 1 went live', detail: '' })
    expect(some([]).title).toBe('Nothing that was read went live')
    expect(some([sent(1, HOUR, { status: 'failed' })]).detail).toBe('1 failed, nothing went live after it yet.')
    expect(say({ env: a, sent: [failed(1, HOUR)] }, { env: b, sent: [sent(9, 0)] })).toBe(
      '1 failed, nothing went live after it yet.',
    )
    expect(say({ env: a, sent: [failed(2, HOUR), failed(1, 2 * HOUR)] })).toBe(
      '2 failed, nothing went live after them yet.',
    )
    expect(say({ env: a, sent: [failed(4, HOUR), sent(3, 2 * HOUR), failed(2, 3 * HOUR)] })).toBe(
      '2 failed, nothing went live after 1 of them yet.',
    )
    expect(say({ env: a, sent: [sent(3, HOUR), failed(2, 2 * HOUR), failed(1, 3 * HOUR)] })).toBe(
      '2 failed, another went live after each within a day.',
    )
    expect(say({ env: a, sent: [sent(3, HOUR), failed(2, 40 * HOUR)] })).toBe('1 failed, another went live since.')
    expect(say({ env: a, sent: [sent(3, HOUR), failed(2, 40 * HOUR), failed(1, 41 * HOUR)] })).toBe(
      '2 failed, another went live after each.',
    )
    expect(say({ env: a, sent: [sent(3, HOUR)] })).toBe('None failed.')
  })

  it('says what waits and what is on its way, and draws none that was canceled or replaced', () => {
    const told = weekOf([
      {
        env: a,
        sent: [
          sent(6, 0, { took: null, status: 'in_progress' }),
          sent(5, HOUR, { took: null, status: 'needs_action' }),
          sent(4, HOUR, { status: 'canceled' }),
          sent(3, HOUR, { status: 'replaced' }),
        ],
      },
    ])
    expect([told.title, told.detail]).toEqual(['Nothing went live', '1 waits, 1 is on its way.'])
    expect(told.bars.map((x) => x.went)).toEqual(['waits', 'going'])
  })
})

describe('how tall the bars are', () => {
  const tall = (...took: (number | null)[]) =>
    tallOf(took.map((t, i) => ({ env: env('a'), sent: sent(i, 0, { took: t }), went: 'live' })))
  it('by how long each took, one that isn’t over as a usual one', () => {
    expect(tall(MINUTE, 2 * MINUTE, 4 * MINUTE)).toEqual([0.25, 0.5, 1])
    expect(tall(MINUTE, 2 * MINUTE, 4 * MINUTE, null)[3]).toBe(0.5)
    expect(tall(null)).toEqual([1])
    expect(tall()).toEqual([])
  })
  it('so that one that waited for hours hides none of the others, and a clock that went back is no time', () => {
    const [a, b, c, long, back] = tall(MINUTE, 2 * MINUTE, 3 * MINUTE, 9 * HOUR, -MINUTE)
    expect([a, b, c].every((x) => x > 0.1)).toBe(true)
    expect([long, back]).toEqual([1, 0])
  })
})

describe('where the bars stand', () => {
  const span = { from: at(-7, 15), to: at(0, 15) }
  const xs = (...ats: number[]) => laid(ats, span, 700).at.map((b) => b.x)

  it('each with its middle at its time but on its own day, a hundred to the day here', () => {
    expect(xs(span.from, at(-3, 15), at(0, 3))).toEqual([0, 400, 645])
    expect(laid([], span, 700)).toEqual({ at: [], each: 10, cut: null })
  })

  it('beside one another where several went up together, never over the edge', () => {
    expect(xs(at(0, 14), at(0, 14, 30), at(0, 15))).toEqual([670, 680, 690])
    expect(xs(span.from, span.from, span.from)).toEqual([0, 10, 20])
  })

  it('never on another day: a busy one makes all of them narrower, then shows its newest and says so', () => {
    const busy = (n: number) => Array.from({ length: n }, (_, i) => at(-3, 15) + i * MINUTE)
    const twenty = laid([at(-5), ...busy(20)], span, 700)
    expect([twenty.each, twenty.cut, twenty.at.length]).toEqual([5, null, 21])
    const all = [at(-5), ...busy(90), at(-1)]
    const ninety = laid(all, span, 700)
    expect([ninety.each, ninety.cut, ninety.at.length]).toEqual([4, 25, 27])
    for (const { i, x } of ninety.at.slice(1, -1)) {
      expect(x).toBeGreaterThanOrEqual(400)
      expect(x + ninety.each).toBeLessThanOrEqual(500)
      // The newest of that day.
      expect(i).toBeGreaterThan(90 - 25)
    }
  })
})
