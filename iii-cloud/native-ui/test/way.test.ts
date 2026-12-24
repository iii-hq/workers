/** The way back to the version before says how that one was, and is the brightest button only where it is the likeliest thing to do. */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import type { Bars, Deployment } from '../src/model/api'
import { wayOf, wayText } from '../src/model/deploys'
import { app, DESK, FOLD, hold, PHONE, read, type Worker, worker } from './fake'
import { LIVE, mended } from './hands'
import { giveInside, inside } from './inside'
import { DAY_FROM, HOUR, type Json, MINUTE, NOW, world } from './world'

let host: TestHost
afterEach(() => host?.dispose())
const BACK = 'back:cour-prod'
const open = async (w: Worker, env: object = PHONE, page = 'env') => {
  host = await app(giveInside(w, inside()), { env } as never)
  await host.mount(page, { id: 'cour-prod' })
  await host.tick(600)
  return w
}
/** The line under the buttons. */
const line = () => read(host, 'steps').filter((t) => /served for|answer/.test(t))
const QUARTER = 15 * MINUTE
/** #58 served for 50 minutes, and failed as much as what serves by then does. */
const failedToo = () => {
  // #59 has a whole count of its own by now.
  const w = worker(mended(true, LIVE, 2))
  const d = w.cloud.deployments['cour-prod'].find((x) => x.number === 58) as Json
  d.finished_at = new Date(Date.parse(String(d.finished_at)) - 36 * MINUTE).toISOString()
  return w
}
/** #57 went live so many minutes into a bar, `served` after #56, and all of it fails since; not one failed before. */
const broke = (into: number, served: number, w = worker(world({ deaths: [] }))) => {
  const all = w.cloud.deployments['cour-prod']
  const one = (n: number) => all.find((d) => d.number === n) as Json
  const live = DAY_FROM + 90 * QUARTER + into * MINUTE
  one(57).finished_at = new Date(live).toISOString()
  one(56).finished_at = new Date(live - served).toISOString()
  w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q, i) => {
    const after = Math.min(1, Math.max(0, (DAY_FROM + (i + 1) * QUARTER - live) / QUARTER))
    return { ...q, requests: 600, errors: Math.floor(600 * after) }
  })
  // Nothing restarts: only the requests say that it fails.
  w.cloud.projects[0].envs[0].looping = []
  w.cloud.projects[0].envs[0].health = 'healthy'
  return w
}
const BAR = DAY_FROM + 90 * QUARTER
/** What the card says of how it began: its words, and the times the app writes. */
const card = () => {
  const out: unknown[] = []
  const walk = (n: ReturnType<TestHost['find']>) => {
    if (n.props?.role === 'strong') out.push(n.props.text ?? n.props.at)
    for (const kids of Object.values(n.slots ?? {})) kids.forEach(walk)
  }
  walk(host.find('change'))
  return out
}
/** By the record: when, and never about whose. */
const AGO = 'It began between 1 h 12 min and 1 h 27 min ago'
const quiet = (w: Worker) => {
  w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q) => ({ ...q, errors: 0 }))
  return w
}

describe.each([
  ['a phone', PHONE],
  ['a fold', FOLD],
  ['a desk', DESK],
])('the way back on %s', (_, env) => {
  it('to a version that failed too is said to be that, leads to where the others are, and is no bright button', async () => {
    const w = await open(failedToo(), env)
    expect(host.prop(BACK, 'kind')).toBe('outline')
    expect(host.prop(BACK, 'text')).toBe('Go back to a version')
    expect(line()).toEqual([
      expect.stringMatching(
        /^#58 served for 50 minutes before it, and \d\d+ of [\d,]+ requests failed in the (30|45) minutes that can be told apart\.$/,
      ),
    ])
    await host.press(BACK)
    await host.tick(300)
    expect(host.deck.at(-1)).toMatchObject({ name: 'back', params: { env: 'cour-prod' } })
    expect(w.cloud.writes).toEqual([])
  })
  it('is bright while it fails and the version before was well', async () => {
    await open(worker(world()), env)
    expect([host.prop(BACK, 'text'), host.prop(BACK, 'kind')]).toEqual(['Back to #56', 'primary'])
    expect(line()).toEqual([
      expect.stringMatching(
        /^Press and hold\. #56 served for 20 hours before it, and (none|\d) of [\d,]+ requests failed( in the 19 hours that can be told apart)?\.$/,
      ),
    ])
  })
})

describe('the brightest button', () => {
  it('is none that goes back while all is well, though that version was well too', async () => {
    const w = quiet(worker(mended()))
    await open(w)
    expect([host.prop(BACK, 'text'), host.prop(BACK, 'kind')]).toEqual(['Back to #58', 'outline'])
    expect(line()).toEqual(['Press and hold. #58 served for 14 minutes before it.'])
    await hold(host, BACK)
    await host.tick(300)
    expect(w.cloud.writes).toHaveLength(1)
  })
  it('is none that goes back where nobody knows how that version was', async () => {
    const w = worker(world())
    // It served two days ago: its requests aren't in the day that is counted.
    for (const d of w.cloud.deployments['cour-prod']) {
      const back = 3 * 86_400_000
      if (d.number === 57) d.finished_at = new Date(Date.parse(String(d.finished_at)) - back).toISOString()
      if (d.number === 56) d.finished_at = new Date(Date.parse(String(d.finished_at)) - back - 60_000).toISOString()
    }
    await open(w)
    expect(host.prop(BACK, 'kind')).toBe('outline')
    expect(line()).toEqual([expect.stringMatching(/^Press and hold\. #56 served for [^,]* before it\.$/)])
  })
})

describe('a version that fails from its first request on', () => {
  it.each([
    0, 1, 7, 8, 9, 14,
  ])('blames nothing of it on the one before, %d minutes into a bar, and that one is the likeliest way out', async (into) => {
    await open(broke(into, 3 * HOUR))
    expect([host.prop(BACK, 'text'), host.prop(BACK, 'kind')]).toEqual(['Back to #56', 'primary'])
    expect(line()).toEqual([
      into
        ? 'Press and hold. #56 served for 3 hours before it, and none of 6,600 requests failed in the 2 h 45 min that can be told apart.'
        : 'Press and hold. #56 served for 3 hours before it, and none of 7,200 requests failed.',
    ])
  })
  it.each([1, 8, 14])('is not known to be better than one of ten minutes, %d minutes into a bar', async (into) => {
    await open(broke(into, 10 * MINUTE))
    // No bar is all its own, and where they share one nobody can say which of them it was.
    const shared = into === 14
    expect([host.prop(BACK, 'text'), host.prop(BACK, 'kind')]).toEqual([
      shared ? 'Go back to a version' : 'Back to #56',
      'outline',
    ])
    expect(line()).toEqual([
      shared
        ? '#56 served for 10 minutes before it. It may have failed before #57 came.'
        : 'Press and hold. #56 served for 10 minutes before it.',
    ])
  })
  it.each([
    ['a phone', PHONE],
    ['a fold', FOLD],
    ['a desk', DESK],
  ])('has the same way out while its own day can’t be read and the projects count it by the hour, on %s', async (_, env) => {
    const w = broke(9, 3 * HOUR)
    w.cloud.refused['/cour-prod/traffic'] = { status: 503, code: 'DOWN', message: 'x' }
    await open(w, env)
    expect((host.prop('requests', 'series') as number[]).length).toBeLessThanOrEqual(4)
    expect([host.prop(BACK, 'text'), host.prop(BACK, 'kind')]).toEqual(['Back to #56', 'primary'])
    expect(line()).toEqual([
      'Press and hold. #56 served for 3 hours before it, and none of 4,800 requests failed in the 2 hours that can be told apart.',
    ])
    const from = DAY_FROM + 22 * HOUR
    expect(card()).toEqual(['It began between', from, 'and', from + HOUR, '#57 went live at', from + 39 * MINUTE])
  })
  it('leaves none of its failures to one of 20 hours by the hour either', async () => {
    const w = worker(world())
    w.cloud.refused['/cour-prod/traffic'] = { status: 503, code: 'DOWN', message: 'x' }
    await open(w)
    expect(line()).toEqual([
      expect.stringMatching(
        /^Press and hold\. #56 served for 20 hours before it, and none of [\d,]+ requests failed in the 19 hours that can be told apart\.$/,
      ),
    ])
  })
  it.each([
    0, 1, 9, 14,
  ])('has its time beside the time it began in, %d minutes into a bar: both are facts, and no cause', async (into) => {
    const w = broke(into, 3 * HOUR)
    await open(w)
    expect(card()).toEqual(['It began between', BAR, 'and', BAR + QUARTER, '#57 went live at', BAR + into * MINUTE])
    await host.mount('needs', {})
    await host.tick(600)
    expect(read(host, 'failing:cour-prod').join(' ')).toContain(
      'It began in the same 15 minutes in which #57 went live.',
    )
    await host.mount('activity', { project: 'courier' })
    await host.tick(600)
    expect(read(host, 'activity-title')).toEqual([AGO])
    expect(read(host, 'after')).toEqual(['Within 15 minutes from then'])
    expect(read(host).join(' ')).not.toMatch(/(before it began|after) #5[67]|after Mira|before it began|the time of/)
  })
  it('is not said to be of that time a bar later: it is said how long after', async () => {
    const w = broke(0, 3 * HOUR)
    const d = w.cloud.deployments['cour-prod'].find((x) => x.number === 57) as Json
    d.finished_at = new Date(Date.parse(String(d.finished_at)) - MINUTE).toISOString()
    await open(w)
    expect(read(host, 'change')).toContain('#57 went live 1 minute before it began')
  })
  it.each([
    ['a phone', PHONE],
    ['a desk', DESK],
  ])('has all of its failures, and the one before none, side by side on %s', async (_, env) => {
    await open(broke(9, 3 * HOUR), env)
    await host.mount('back', { env: 'cour-prod' })
    await host.tick(600)
    expect(read(host, 'side:56')).toEqual(
      expect.arrayContaining(['Served 3 hours', '6,600 requests in 2 h 45 min, none failed']),
    )
    expect(read(host, 'side:57').at(-1)).toMatch(/^([\d,]+) of \1 failed in 1 h \d+ min$/)
    const drawn = (n: number) => (host.prop(`bars:${n}`, 'series') as number[]).reduce((a, x) => a + x, 0)
    expect(drawn(56)).toBe(6600)
  })
  it('says why nothing is said of the requests of one that shares all of its bars', async () => {
    await open(broke(9, 10 * MINUTE))
    await host.mount('back', { env: 'cour-prod' })
    await host.tick(600)
    expect(read(host, 'side:56').slice(-2)).toEqual(['Served 10 minutes', 'Its requests can’t be told apart'])
    expect(host.findAll('bars:56')).toEqual([])
    expect(read(host, 'side:56').join(' ')).not.toMatch(/failed/)
  })
})

describe('what is said of the version before', () => {
  it('is nothing where there is none, or where something is in the way', () => {
    expect(wayOf([], null, null)).toBeNull()
  })
  it('counts one request as one', () => {
    const b = { target: { number: 8 }, served: HOUR, bad: false } as never as Parameters<typeof wayText>[0]
    expect(wayText({ ...b, count: { requests: 1, errors: 0, ms: HOUR } })).toBe(
      '#8 served for 1 hour before it, and none of 1 request failed.',
    )
    expect(wayText({ ...b, count: { requests: 1, errors: 1, ms: 45 * MINUTE } })).toBe(
      '#8 served for 1 hour before it, and 1 of 1 request failed in the 45 minutes that can be told apart.',
    )
    expect(wayText({ ...b, count: null })).toBe('#8 served for 1 hour before it.')
    expect(wayText({ ...b, served: null, count: null })).toBe('')
  })
  /** #9 went live `into` minutes after a bar began, #8 `served` before that; every bar has 100 requests, `errors` of them failed. */
  const way = (into: number, served: number, errors: (i: number) => number) => {
    const live = NOW - 5 * QUARTER + into * MINUTE
    const one = (n: number, at: number) => ({
      id: `d${n}`,
      number: n,
      status: 'ready',
      finishedAt: at,
      current: n === 9,
    })
    const all = [one(9, live), one(8, live - served), one(7, NOW - 72 * HOUR)] as unknown as Deployment[]
    const each = Array.from({ length: 96 }, (_, i) => i)
    const bars = {
      ...{ from: NOW - 96 * QUARTER, every: QUARTER, asOf: NOW, timed: null, quick: null },
      ...{ requests: each.map(() => 100), errors: each.map((i) => errors(95 - i)) },
    } as Bars
    return wayOf(all, bars, null)
  }
  it('is a number only where most of its time was counted', () => {
    expect(way(14, 44 * MINUTE, () => 0)).toMatchObject({ count: { requests: 200, ms: 30 * MINUTE }, bad: false })
    // A quarter of an hour of 34 minutes, all of it well: that says too little of the rest.
    expect(way(5, 34 * MINUTE, () => 0)).toMatchObject({ count: null, bad: false })
    // That it failed then is so, whatever the rest was.
    expect(way(5, 34 * MINUTE, () => 60)).toMatchObject({ count: { requests: 100, errors: 60 }, bad: true })
  })
  it('has nothing of a bar it shares, on either side', () => {
    // The bar #8 came in, and the one #9 came in.
    expect(way(7, 60 * MINUTE, (i) => (i === 4 || i === 8 ? 100 : 0))?.count).toEqual({
      ...{ requests: 300, errors: 0, ms: 45 * MINUTE },
    })
  })
})
