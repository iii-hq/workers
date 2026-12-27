/**
 * The minutes after a version came where requests failed: what is counted is from before it. Until something of its own
 * is, no page and no widget says that it fails, nor that it is well, and none offers to go back once more.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import type { Bars, Deployment } from '../src/model/api'
import { ownOf } from '../src/model/day'
import { wayOf } from '../src/model/deploys'
import { wayBack } from '../src/model/versions'
import {
  app,
  aside,
  called,
  crowded,
  DESK,
  FOLD,
  greedy,
  nameless,
  PHONE,
  read,
  tagged,
  tight,
  type Worker,
  worker,
} from './fake'
import { cameBack, withHands } from './hands'
import { giveInside, inside } from './inside'
import { PAGES } from './pages'
import { at, calm, deployment, iso, type Json, MINUTE, NOW, type World, world } from './world'

let host: TestHost
afterEach(() => {
  const { errors, exceptions, violations } = host ?? {}
  host?.dispose()
  if (host) expect([errors, exceptions, violations]).toEqual([[], [], []])
})
const ROOMS = [
  ['a phone', PHONE],
  ['a foldable', FOLD],
  ['a desk', DESK],
] as const
const CELLS = {
  S: { size: 'S', w: 170, h: 118 },
  M: { size: 'M', w: 352, h: 118 },
  L: { size: 'L', w: 352, h: 300 },
} as const
/**
 * #58 came at 15:09. iii cloud reads its counters every five minutes, so by 15:14 none of what is counted is from
 * before it any more: the first quarter of its own is the one that begins at 15:15, and is over at 15:30.
 */
const [LIVE, DUE] = [at(0, 15, 9), at(0, 15, 30)]
const ENV = 'cour-prod'
const spec = (w: World) => w.projects[0].envs[0]
/** courier fails since 14:10, and #56 is back at `live`. `more`: something else than a way back came. */
function back(cloud = world(), live = LIVE, more: Json = { type: 'rollback', rollback_of: 'dep-cour-prod-56' }) {
  const all = cloud.deployments[ENV]
  for (const d of all) d.current = false
  const photo = { by: 'Ana', sha: '3a90f61', message: 'Show the courier’s photo' }
  all.unshift(deployment({ n: 58, env: ENV, asked: live - 41_000, took: 41, ...photo, current: true, more }))
  Object.assign(spec(cloud), { looping: [], health: 'healthy' })
  cloud.calm = live
  // The last reading is from before it.
  cloud.day = { asOf: Math.min(live, NOW) - MINUTE, moved: 0 }
  return cloud
}
/** iii cloud counts on up to then: each quarter that began since 15:15, as [requests, failed]. */
function count(w: World, asOf: number, ...since: [requests: number, errors: number][]) {
  const day = w.days[ENV].slice(-96)
  w.days[ENV] = [...day.slice(since.length), ...since.map(([requests, errors]) => ({ requests, errors }))]
  w.day = { asOf, moved: since.length }
}
/** The same where one in twelve fails all day long. */
const allDay = () => {
  const cloud = back()
  cloud.days[ENV] = cloud.days[ENV].map((q) => ({ ...q, errors: Math.round(q.requests / 12) }))
  return cloud
}
/** iii cloud goes on looking at its workers while the clock goes. */
const able = (cloud: World, hands: Json[] = [], now = NOW): Worker => {
  const w = withHands(giveInside(worker(cloud), inside()), () => hands)
  const api = w.more['iii-cloud::api']
  w.more['iii-cloud::api'] = (p, on) => {
    cloud.passed = on.clock - now
    return api(p, on)
  }
  return w
}
async function open(w: Worker, page: string, params: Json = {}, env: Json = PHONE) {
  host = await app(w, { env })
  await host.mount(page, params as never)
  await host.tick(600)
}
const env = (w: Worker, room: Json = PHONE) => open(w, 'env', { id: ENV }, room)
const there = (tag: string) => host.findAll(tag).length > 0
const times = (tag: string) =>
  host.findAll({ type: 'Timestamp' } as never, { within: host.find(tag).id }).map((n) => n.props?.at)
const all = () => read(host).join(' | ')
/** Up to a time of the clock. */
const until = (to: number) => host.tick(to - host.clock)

describe('a version that came where it failed', () => {
  it.each(ROOMS)('is said to be live, and nothing of how it does, on %s', async (_, room) => {
    await env(able(back()), room)
    expect(read(host, 'how')).toEqual(['production', 'Just changed at', '3 min ago'])
    expect(times('how')).toEqual([LIVE])
    expect(read(host, 'trouble')).toEqual(['#56 is back, as #58'])
    expect(read(host, 'fresh')).toEqual(['What is counted is from before it.', 'Its first count comes after'])
    expect(times('first-count')).toEqual([DUE])
    expect(all()).not.toMatch(/Failing|It is well|requests? in \d+ fails/)
    // What was drawn stays, and the clock stands where the red ends.
    expect(there('bad')).toBe(true)
    expect(there('memory:live')).toBe(true)
    expect(host.prop('requests', 'selected')).toBe(11)
    // An agent can have it. To go back once more is where the versions are.
    expect(there('hand')).toBe(true)
    expect([there(`back:${ENV}`), there('back-line')]).toEqual([false, false])
    // `Back to #56` is only how that version is called.
    expect(host.findAll({ type: 'Button' } as never).map((n) => n.props?.text)).not.toContainEqual(
      expect.stringMatching(/back/i),
    )
  })
  it('is never what is there now, for that is of the version before it', async () => {
    // It came after the last quarter that is counted.
    const live = at(0, 15, 16)
    const cloud = back(world(), live)
    cloud.day = { asOf: at(0, 15, 14), moved: 0 }
    host = await app(able(cloud), { env: PHONE, now: live + MINUTE })
    await host.mount('env', { id: ENV })
    await host.tick(600)
    expect(read(host, 'trouble')).toEqual(['#56 is back, as #58'])
    expect(read(host, 'moment')[0]).toBe('to')
  })
  it('has the way back where its versions are, and no bright one', async () => {
    await open(able(back()), 'env', { id: ENV, tab: 'deploys' })
    expect(tagged(host, 'go-back')).toHaveLength(1)
    expect(host.prop('go-back', 'kind')).toBe('outline')
  })
  it('offers no way back either while another version waits', async () => {
    const cloud = back()
    const next = deployment({
      n: 59,
      env: ENV,
      asked: NOW - 20_000,
      by: 'Leo',
      sha: 'c1d2e3f',
      message: 'Try',
    })
    cloud.deployments[ENV].unshift({ ...next, status: 'needs_action' })
    await env(able(cloud))
    expect(read(host, 'trouble')[0]).toContain('#59')
    expect([there(`back:${ENV}`), there('back-line')]).toEqual([false, false])
  })
  it.each([-3, 3])('says when by iii cloud’s own clock, on a device %s hours away from it', async (hours) => {
    const now = NOW + hours * 60 * MINUTE
    host = await app(able(back(), [], now), { env: PHONE, now })
    await host.mount('env', { id: ENV })
    await host.tick(600)
    expect(read(host, 'fresh')[1]).toBe('Its first count comes after')
    expect(times('first-count')).toEqual([DUE])
  })
  it('is named by its number where nothing came back: a push, or the same commit once more', async () => {
    await env(able(back(world(), LIVE, {})))
    expect(read(host, 'trouble')).toEqual(['#58 is live'])
    host.dispose()
    await env(able(back(world(), LIVE, { type: 'retry' })))
    expect(read(host, 'trouble')).toEqual(['#58 is live'])
  })
  it('is handed to an agent with what failed until it came', async () => {
    const w = able(back())
    await env(w)
    await host.press('hand')
    await host.press('hand:prepare')
    await host.tick(100)
    expect(called(host, 'iii-cloud::handoff')).toMatchObject([
      { environment_id: ENV, moment: { from: iso(at(0, 14, 10)), deployment_id: 'dep-cour-prod-58' } },
    ])
  })
  it('didn’t work again yet, by who changed what', async () => {
    await open(able(back()), 'activity', { project: 'courier' })
    expect(read(host, 'activity-title')).toEqual(['It failed for 1 h 15 min'])
    expect(all()).toContain('Whether it works now isn’t known yet')
    expect(all()).not.toMatch(/works again|fails now|It began/)
  })
  it('isn’t told as failing in everyone’s day, and keeps its place there', async () => {
    await open(able(back()), 'day')
    expect(read(host, 'stories')).toEqual(['courier had a bad hour at', 'shop had a bad hour at'])
    expect(tagged(host, 'lane:')[0]).toBe(ENV)
  })
})

describe('the first page', () => {
  const CHANGED = `changed:${ENV}`
  it('has it at the top, and not among what needs somebody', async () => {
    await open(able(back()), 'root')
    const [title, detail] = read(host, 'headline')
    expect(title).toBe('1 needs you')
    expect(detail).toContain('courier production just changed.')
    expect(detail).not.toMatch(/failing/)
    const cards = [...tagged(host, 'changed:'), ...tagged(host, 'failing:')]
    expect(cards).toEqual([ENV])
    expect(all().indexOf('#56 is back, as #58')).toBeLessThan(all().indexOf('Waits for you'))
    expect(read(host, CHANGED)).toEqual([
      'Just changed',
      'production',
      'courier,',
      'since',
      '#56 is back, as #58',
      '#57',
      '#58',
      'What is counted is from before it.',
      'Its first count comes after',
      'Look closer',
    ])
    expect(times(CHANGED)).toEqual([LIVE, DUE])
    expect(host.prop(CHANGED, 'tone') ?? 'default').toBe('default')
    expect(read(host, `env:${ENV}`)).toEqual(['production', 'Just changed', '#58'])
    await host.press(`open:${CHANGED}`)
    expect(host.deck.at(-1)).toMatchObject({ name: 'env', params: { id: ENV } })
  })
  it('names it where nobody needs anything, and calls nothing well for it', async () => {
    const cloud = back(calm())
    cloud.days[ENV] = world().days[ENV]
    cloud.deployments[ENV] = cloud.deployments[ENV].filter((d) => Number(d.number) !== 57)
    await open(able(cloud), 'root')
    expect(read(host, 'headline')).toEqual([
      'courier production just changed',
      'Whether it works isn’t known yet. The rest answers.',
    ])
  })
  it('keeps its place and what it draws on a foldable and on a desk', async () => {
    await open(able(back()), 'root', {}, FOLD)
    expect(tagged(host, 'env:')[0]).toBe(ENV)
    expect(read(host, `env:${ENV}`)).toEqual(['courier production', 'Just changed', '#58'])
    host.dispose()
    await open(able(back()), 'root', {}, DESK)
    expect(tagged(host, 'line:')[0]).toBe(ENV)
    expect(read(host, `open:${ENV}`)).toEqual(['Just changed'])
    expect(host.prop(`bars:${ENV}`, 'height')).toBeGreaterThan(60)
    expect(there(`memory-of:${ENV}`)).toBe(true)
    // How many failed is said, and not in red beside #58.
    const [count] = host
      .findAll({ type: 'Text' } as never)
      .filter((n) => / of [\d,]+ failed$/.test(String(n.props?.text)))
    expect(count.props?.tone).toBe('muted')
    expect(read(host, `does:${ENV}`)).toEqual([
      '#56 is back, as #58',
      'What is counted is from before it.',
      'Its first count comes after',
      'Look closer',
    ])
  })
})

describe('on Home', () => {
  const widget = async (
    id: string,
    size: keyof typeof CELLS,
    w = able(back()),
    params: Json = { environment: ENV },
  ) => {
    host = await app(w, {})
    await host.mountWidget(id, params as never, CELLS[size])
    await host.tick(600)
    return read(host, `home-${id}`)
  }
  it('what needs you tells it, and doesn’t count it', async () => {
    expect(await widget('needs', 'S', able(back()), {})).toEqual(['1', 'needs you', 'support'])
    host.dispose()
    const said = await widget('needs', 'M', able(allDay()), {})
    expect(said.slice(0, 3)).toEqual([
      'courier production',
      '#56 is back, as #58',
      'What is counted is from before it.',
    ])
    expect(times('home-needs')).toEqual([DUE])
    expect(host.prop('home-needs', 'tone')).toBeUndefined()
    expect(host.prop('home-needs', 'badge')).toBeUndefined()
    expect(host.prop('answer', 'text')).toBe('Look closer')
  })
  it('what needs you goes over it to the others, in their order', async () => {
    const cloud = back()
    cloud.projects[3].envs[0].health = 'down'
    await widget('needs', 'M', able(cloud), {})
    const told: unknown[] = []
    for (let i = 0; i < 4; i++) {
      told.push([read(host, 'need-title')[0], host.prop('home-needs', 'badge')])
      await host.press('next')
    }
    expect(told).toEqual([
      ['It doesn’t answer', '1 of 2'],
      ['#56 is back, as #58', undefined],
      ['#88 needs a value for CHAT_WEBHOOK_SECRET', '2 of 2'],
      ['It doesn’t answer', '1 of 2'],
    ])
    host.dispose()
    const large = await widget('needs', 'L', able(cloud), {})
    expect(large.join(' | ')).toContain('courier production just changed.')
    expect(large).toContain('2 need you')
  })
  it('what serves and the day say nothing against it', async () => {
    expect((await widget('serving', 'M')).slice(-1)).toEqual(['serving for 3 minutes, not counted yet'])
    host.dispose()
    await widget('day', 'M', able(allDay()))
    expect(read(host, 'day-text')).toEqual([expect.stringMatching(/^[\d,]+ of [\d,]+ failed, #58 just came$/)])
    expect(host.prop('day-text', 'tone')).toBe('secondary')
    host.dispose()
    expect((await widget('everyone', 'L', able(back()), {})).join(' ')).not.toMatch(/fails/)
  })
})

describe('as the clock goes over its first count', () => {
  /** 15:21: five minutes of its own are counted. 15:31: a whole quarter, and a minute of the next. */
  const [PART, WHOLE] = [at(0, 15, 21), at(0, 15, 31)]
  async function goes(part: [number, number], whole: [number, number], w = able(back())) {
    await env(w)
    await until(PART)
    count(w.cloud, PART - MINUTE, part)
    await host.tick(2 * MINUTE)
    const then = [read(host, 'how')[1], read(host, 'fresh')[0]]
    await until(WHOLE)
    count(w.cloud, WHOLE - MINUTE / 2, whole, [9, 0])
    // One reading had its quarter already: the day goes on from where it was.
    w.cloud.days[ENV] = [
      ...world().days[ENV].slice(2),
      { requests: whole[0], errors: whole[1] },
      { requests: 9, errors: 0 },
    ]
    await host.tick(2 * MINUTE)
    return then
  }
  it('is well by a whole count of its own, and not before', async () => {
    const w = able(back())
    expect(await goes([300, 0], [900, 0], w)).toEqual(['Just changed at', 'No whole count is its own yet.'])
    expect([read(host, 'how')[1], ...read(host, 'trouble')]).toEqual(['Well', 'It is well'])
    expect(there('fresh')).toBe(false)
    expect(there(`back:${ENV}`)).toBe(true)
    await host.mount('root')
    await host.tick(600)
    expect(tagged(host, 'changed:')).toEqual([])
    expect(all()).not.toContain('just changed')
  })
  it('fails by the numbers of its own alone, and since the first failed one where none between them worked', async () => {
    await goes([300, 6], [900, 90])
    expect(read(host, 'how').slice(1, 2)).toEqual(['Failing since'])
    expect(times('how')).toEqual([at(0, 14, 10)])
    expect(read(host, 'trouble')).toEqual(['1 request in 10 fails'])
    expect(there(`back:${ENV}`)).toBe(true)
  })
  it('fails since its own count where one between them worked', async () => {
    const cloud = back()
    cloud.days[ENV] = cloud.days[ENV].map((q, i) => (i === 95 ? { ...q, errors: 0 } : q))
    const w = able(cloud)
    await env(w)
    expect(read(host, 'trouble')).toEqual(['#56 is back, as #58'])
    await until(WHOLE)
    w.cloud.days[ENV] = [...cloud.days[ENV].slice(2), { requests: 900, errors: 90 }, { requests: 20, errors: 2 }]
    w.cloud.day = { asOf: WHOLE - MINUTE / 2, moved: 2 }
    await host.tick(2 * MINUTE)
    expect(read(host, 'trouble')).toEqual(['1 request in 10 fails'])
    expect(times('how')).toEqual([at(0, 15, 15)])
  })
  it('is said the same while its own day is on its way, and the projects have a newer count by the hour', async () => {
    const w = able(back())
    await env(w)
    const api = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, on) =>
      String(p.path).endsWith(`/${ENV}/traffic`) ? new Promise(() => undefined) : api(p, on)
    count(w.cloud, at(0, 15, 14))
    for (let i = 0; i < 8; i++) {
      await host.tick(MINUTE / 2)
      expect(read(host, 'trouble')).toEqual(['#56 is back, as #58'])
    }
  })
  it('fails at once where its first minutes show it already', async () => {
    const w = able(back())
    await env(w)
    await until(PART)
    count(w.cloud, PART - MINUTE, [300, 60])
    await host.tick(2 * MINUTE)
    expect(read(host, 'trouble')).toEqual(['1 request in 5 fails'])
  })
  it('is quiet where nobody came by then, and well only once somebody did', async () => {
    const w = able(back())
    await env(w)
    await until(WHOLE)
    count(w.cloud, WHOLE - MINUTE / 2, [0, 0], [0, 0])
    await host.tick(2 * MINUTE)
    expect(read(host, 'how').slice(1)).toEqual(['Quiet since', 'for 18 min'])
    expect(times('how')).toEqual([at(0, 15, 15)])
    expect(read(host, 'trouble')).toEqual(['#56 is back, as #58'])
    expect(read(host, 'fresh')).toEqual(['No request was counted since. Whether it works isn’t known.'])
    // The first ones aren't a whole count yet, nor is it quiet with them.
    await until(at(0, 15, 40))
    count(w.cloud, at(0, 15, 39), [30, 0])
    w.cloud.days[ENV] = [...world().days[ENV].slice(2), { requests: 0, errors: 0 }, { requests: 30, errors: 0 }]
    w.cloud.day = { asOf: at(0, 15, 39), moved: 2 }
    await host.tick(2 * MINUTE)
    expect(read(host, 'how')[1]).toBe('Just changed at')
    expect(times('first-count')).toEqual([at(0, 15, 45)])
    await until(at(0, 15, 47))
    w.cloud.days[ENV] = [
      ...world().days[ENV].slice(3),
      { requests: 0, errors: 0 },
      { requests: 60, errors: 0 },
      { requests: 0, errors: 0 },
    ]
    w.cloud.day = { asOf: at(0, 15, 46), moved: 3 }
    await host.tick(2 * MINUTE)
    expect(read(host, 'trouble')).toEqual(['It is well'])
  })
  it('names no hour that is over where the count is a little late', async () => {
    const w = able(back())
    await env(w)
    await until(at(0, 15, 25))
    count(w.cloud, at(0, 15, 25), [500, 0])
    await until(WHOLE)
    expect(read(host, 'fresh')[1]).toBe('Its first count comes in the next minutes')
  })
})

/** #57 comes and half of them fail, eight minutes later #56 is back and every request gets through: 60 a minute. */
const quick = (live = LIVE) => {
  const cloud = back(world(), live)
  const bad = cloud.deployments[ENV].find((d) => d.number === 57) as Json
  const [asked, came] = [iso(live - 11 * MINUTE), iso(live - 8 * MINUTE)]
  Object.assign(bad, { created_at: asked, started_at: asked, finished_at: came })
  counts(cloud, at(0, 15, 12), live)
  return cloud
}
/**
 * What iii cloud has counted of it by then. It reads its counters every five minutes, at 15:01 and so on, and spreads
 * evenly what came between two readings: some of what failed before `live` stands after it.
 */
function counts(cloud: World, now: number, live = LIVE, a = 60) {
  const EVERY = 5 * MINUTE
  const reading = (t: number, round = Math.floor) => at(0, 15, 1) + round((t - at(0, 15, 1)) / EVERY) * EVERY
  const asOf = reading(now)
  const failed = (t: number) => (Math.max(0, Math.min(t, live) - (live - 8 * MINUTE)) / MINUTE) * (a / 2)
  const spread = (t: number) => {
    const [x, y] = [reading(Math.min(t, asOf)), reading(Math.min(t, asOf), Math.ceil)]
    return x === y ? failed(x) : failed(x) + ((failed(y) - failed(x)) * (Math.min(t, asOf) - x)) / EVERY
  }
  const [from, moved] = [at(0, 14, 45), Math.floor((asOf - at(0, 15)) / (15 * MINUTE))]
  const since = Array.from({ length: moved + 2 }, (_, i) => {
    const [start, end] = [from + i * 15 * MINUTE, from + (i + 1) * 15 * MINUTE]
    const requests = Math.round((Math.max(0, Math.min(end, asOf) - start) / MINUTE) * a)
    return { requests, errors: Math.round(spread(end) - spread(start)) }
  })
  const fine = world().days[ENV].map((q) => ({ ...q, errors: 0 }))
  cloud.days[ENV] = [...fine.slice(moved + 2), ...since]
  cloud.day = { asOf, moved }
}

describe('who goes back in the very quarter in which it began', () => {
  /** Every minute from 15:12 to 15:50, as it is told there. */
  async function minutes<T>(told: () => T, live = LIVE, a = 60): Promise<T[]> {
    const out: T[] = []
    for (let m = 12; m <= 50; m++) {
      await until(at(0, 15, m, 30))
      out.push(told())
      counts(cloud, at(0, 15, m), live, a)
    }
    return out
  }
  let cloud: World
  /** What follows what, each once. */
  const course = (all: unknown[]) => all.filter((x, i) => x !== all[i - 1])
  /** One of each minute of a quarter, from 14:58 to 15:12: what came before it is counted up to five minutes after it. */
  it.each([
    ...Array.from({ length: 15 }, (_, i) => [at(0, 14, 58) + i * MINUTE, 60]),
    [LIVE, 5],
  ])('reads on its page that it just changed, and then that it is well: at %s, with %s a minute', async (live, a) => {
    cloud = quick(live)
    counts(cloud, NOW, live, a)
    await env(able(cloud))
    const all = await minutes(() => read(host, 'how')[1], live, a)
    expect(course(all)).toEqual(['Just changed at', 'Well'])
    // By a whole count that is all its own, and not by its first minutes.
    const own = Math.ceil((live + 5 * MINUTE) / (15 * MINUTE)) * 15 * MINUTE
    const last = at(0, 15, 12) + all.lastIndexOf('Just changed at') * MINUTE
    expect(last).toBeGreaterThanOrEqual(own + 15 * MINUTE)
    expect(last).toBeLessThanOrEqual(own + 22 * MINUTE)
  })
  it('is the same for a way back that failed to deploy and was tried again: iii cloud calls it a retry', async () => {
    cloud = quick()
    Object.assign(cloud.deployments[ENV][0], { type: 'retry', rollback_of: 'dep-cour-prod-56' })
    counts(cloud, at(0, 15, 14))
    await env(able(cloud))
    expect(read(host, 'how')[1]).toBe('Just changed at')
  })
  it('reads the same on the first page, and on Home never the way back to what failed', async () => {
    cloud = quick()
    await open(able(cloud), 'root')
    const cards = await minutes(() => [...tagged(host, 'changed:'), ...tagged(host, 'failing:')].join())
    expect(course(cards)).toEqual([ENV, ''])
    expect(all()).not.toMatch(/failing/)
    host.dispose()
    cloud = quick()
    host = await app(able(cloud), {})
    await host.mountWidget('needs', {} as never, CELLS.M)
    await host.tick(600)
    const said = await minutes(() => `${read(host, 'need-title')[0]}: ${host.prop('answer', 'text')}`)
    expect(course(said)).toEqual([
      '#56 is back, as #58: Look closer',
      '#88 needs a value for CHAT_WEBHOOK_SECRET: Give the value…',
    ])
  })
  it('is told by who changed what that it failed, and until when', async () => {
    cloud = quick()
    counts(cloud, at(0, 15, 14))
    await open(able(cloud), 'activity', { project: 'courier' })
    expect(read(host, 'activity-title')).toEqual(['It failed for 15 minutes'])
    expect(all()).toContain('Whether it works now isn’t known yet')
  })
  it('reads at once that this one fails too, where its own count says so', async () => {
    cloud = quick()
    await env(able(cloud))
    await until(at(0, 15, 21))
    counts(cloud, at(0, 15, 21))
    cloud.days[ENV][95].errors = 72
    await host.tick(2 * MINUTE)
    expect(read(host, 'trouble')).toEqual(['1 request in 5 fails'])
    // It says so, and names none to go back to: somebody left #57, #58 is #56 again, and of #54 nothing is known.
    expect(host.prop(`back:${ENV}`, 'text')).toBe('Go back to a version')
  })
})

describe('the way back is never to what somebody left', () => {
  /** #56 is back as #58, and fails too. */
  const fails = () => {
    const cloud = back(world(), at(0, 14, 31))
    cloud.days[ENV] = cloud.days[ENV].map((q) => ({ ...q, errors: 3 * q.errors }))
    count(cloud, at(0, 15, 14))
    return cloud
  }
  it.each(ROOMS)('names no version on its page, on %s, and says of which it knows what', async (_, room) => {
    await env(able(fails()), room)
    expect(read(host, 'how')[1]).toBe('Failing since')
    expect([host.prop(`back:${ENV}`, 'text'), host.prop(`back:${ENV}`, 'kind')]).toEqual([
      'Go back to a version',
      'outline',
    ])
    expect(read(host, 'back-line').join(' ')).toEqual('#54 served for 2 days before #56.')
    expect(all()).not.toContain('Back to #57')
  })
  it('names none on the first page and on Home either', async () => {
    await open(able(fails()), 'root')
    expect(host.prop(`back:${ENV}`, 'text')).toBe('Go back to a version')
    host.dispose()
    host = await app(able(fails()), {})
    await host.mountWidget('needs', {} as never, CELLS.M)
    await host.tick(600)
    expect(host.prop('answer', 'text')).toBe('Look closer')
  })
  it('names none where its versions are, and none of it is bright', async () => {
    await open(able(fails()), 'env', { id: ENV, tab: 'deploys' })
    expect([host.prop('go-back', 'text'), host.prop('go-back', 'kind')]).toEqual(['Go back to a version', 'outline'])
    await host.press('go-back')
    expect(host.deck.at(-1)).toMatchObject({ name: 'back', params: { env: ENV } })
  })
  it('opens its page on one that nobody left, and says of the others why', async () => {
    await open(able(fails()), 'back', { env: ENV })
    expect(read(host, 'back-title')).toEqual(['Back to #54'])
    await host.press('later')
    await host.tick(600)
    expect([read(host, 'back-title')[0], read(host, 'then')[0]]).toEqual([
      'Back to #56',
      expect.stringMatching(/^#58 is #56 again\./),
    ])
    await host.press('later')
    await host.tick(600)
    expect([read(host, 'back-title')[0], read(host, 'then')[0]]).toEqual([
      'Back to #57',
      expect.stringMatching(/^Somebody went back from #57\./),
    ])
    expect(host.prop('hold-back', 'kind')).toBe('outline')
  })
  it('names the one before them once it is known to have been well', async () => {
    const cloud = fails()
    // #56 came only this morning, and #54 served all night.
    const it = cloud.deployments[ENV].find((d) => d.number === 56) as Json
    Object.assign(it, { created_at: iso(at(0, 9)), started_at: iso(at(0, 9)), finished_at: iso(at(0, 9, 3)) })
    await env(able(cloud))
    expect([host.prop(`back:${ENV}`, 'text'), host.prop(`back:${ENV}`, 'kind')]).toEqual(['Back to #54', 'primary'])
    expect(read(host, 'back-line').join(' ')).toMatch(
      /^Press and hold\. #54 served for .* before #56, and none of [\d,]+ requests failed/,
    )
    host.dispose()
    host = await app(able(cloud), {})
    await host.mountWidget('needs', {} as never, CELLS.M)
    await host.tick(600)
    expect(host.prop('answer', 'text')).toBe('Back to #54…')
    await host.press('answer')
    await host.tick(600)
    expect(read(host, 'back-title')).toEqual(['Back to #54'])
  })
  /** `n`, or `n<m`: m is back as n. The newest first, an hour each. */
  const versions = (...of: string[]) =>
    of.map((x, i) => {
      const [n, m] = x.split('<').map(Number)
      return {
        ...{ id: `d${n}`, number: n, status: 'ready', type: m ? 'rollback' : 'push', rollbackOf: m ? `d${m}` : null },
        ...{ current: !i, finishedAt: NOW - (i + 1) * 60 * MINUTE },
      } as Deployment
    })
  it.each([
    ['the one before, where nobody went back', ['58', '57', '56'], 57],
    ['past the one that was left and the one that is back', ['58<56', '57', '56', '55'], 55],
    ['to the one that was left where there is no other', ['58<56', '57', '56'], 57],
    ['the one that was back, after a push', ['59', '58<56', '57', '56'], 58],
    ['past all that were left, one after the other', ['59<55', '58<56', '57', '56', '55', '54'], 54],
    ['one that was left once, and that somebody took again and kept', ['60', '59<57', '58<56', '57', '56', '55'], 59],
  ])('goes %s', (_, all, to) => {
    expect(wayBack(versions(...all))?.target.number).toBe(to)
  })
  it('goes past it too where the way back was tried again, and not for a version that was only deployed anew', () => {
    const all = (type: string) =>
      versions('58<56', '57', '56', '55').map((d, i) => (i ? d : { ...d, type }) as Deployment)
    expect(wayBack(all('retry'))?.target.number).toBe(55)
    expect(wayBack(all('redeploy'))?.target.number).toBe(57)
  })
  it('is not to what serves already, also where a newer one is ready that doesn’t', () => {
    const all = versions('59', '58<56', '57', '56', '55').map((d) => ({ ...d, current: d.number === 58 }))
    expect(wayBack(all)?.target.number).toBe(55)
  })
  it('is in doubt for each that was left, whoever names it', () => {
    const all = versions('58<56', '57', '56', '55')
    const say = (id?: string) => {
      const b = wayOf(all, null, null, id)
      return b && [b.target.number, b.bad, b.doubt]
    }
    expect(say('d57')).toEqual([57, true, 'Somebody went back from #57.'])
    expect(say('d56')).toEqual([56, true, '#58 is #56 again.'])
    expect(say('d55')).toEqual([55, false, null])
    // By itself it leads past them only to one that is known.
    expect(say()).toEqual([55, true, null])
  })
})

describe('where nobody comes any more', () => {
  /** #56 is back at 10:20, and no request came since. */
  const quiet = () => {
    const live = at(0, 10, 20)
    const cloud = back(world(), live)
    const bad = cloud.deployments[ENV].find((d) => d.number === 57) as Json
    Object.assign(bad, { created_at: iso(at(0, 9)), started_at: iso(at(0, 9)), finished_at: iso(at(0, 9, 3)) })
    cloud.days[ENV] = cloud.days[ENV].map((q, i) => {
      const from = at(0, 15) - (95 - i) * 15 * MINUTE
      return from + 15 * MINUTE > live ? { requests: 0, errors: 0 } : { ...q, errors: Math.round(q.requests / 12) }
    })
    cloud.day = { asOf: at(0, 15, 10), moved: 0 }
    return cloud
  }
  it('is no card at the top, and is said to be quiet and not to be well', async () => {
    await open(able(quiet()), 'root')
    expect([...tagged(host, 'changed:'), ...tagged(host, 'failing:')]).toEqual([])
    expect(read(host, `env:${ENV}`)).toEqual(['production', 'Quiet', '#58'])
    expect(read(host, 'headline')[1]).toContain('No request was counted in courier production since it changed.')
    expect(all()).not.toMatch(/just changed/i)
  })
  it.each(
    ROOMS,
  )('says since when on its page, on %s, and draws nothing of before as if it were now', async (_, room) => {
    await env(able(quiet()), room)
    expect(read(host, 'how').slice(1)).toEqual(['Quiet since', 'for 4 h 42 min'])
    expect(times('how')).toEqual([at(0, 10, 30)])
    expect(read(host, 'trouble')).toEqual(['#56 is back, as #58'])
    expect(read(host, 'fresh')).toEqual(['No request was counted since. Whether it works isn’t known.'])
    expect(host.prop(`back:${ENV}`, 'text')).toBe('Go back to a version')
  })
  it('is the same on Home, and by who changed what', async () => {
    for (const [id, says] of [
      ['serving', 'serving for 4 h 52 min, no request counted yet'],
      ['day', expect.stringMatching(/ failed, #58 came since$/)],
    ] as const) {
      host = await app(able(quiet()), {})
      await host.mountWidget(id, { environment: ENV } as never, CELLS.M)
      await host.tick(600)
      expect(read(host, `home-${id}`)).toContainEqual(says)
      host.dispose()
    }
    await open(able(quiet()), 'activity', { project: 'courier' })
    expect(all()).toContain('Whether it works now isn’t known yet')
  })
  it('isn’t said where nobody knows whether it is up: iii cloud’s last look is old, or there is none', async () => {
    for (const more of [{ looked: NOW - 11 * MINUTE, health: 'down' }, { health: 'unknown' }]) {
      const w = able(quiet())
      Object.assign(spec(w.cloud), more)
      await env(w)
      expect(read(host, 'how')[1]).toBe('Not known')
      if (more.looked) host.dispose()
    }
  })
  it('is the same by the hours, while its own day can’t be read', async () => {
    const w = able(quiet())
    w.cloud.refused[`/${ENV}/traffic`] = { status: 503, code: 'DOWN', message: 'x' }
    await env(w)
    expect(read(host, 'how')[1]).toBe('Quiet since')
  })
})

describe('what isn’t told by the requests', () => {
  const looping = (looked: number): Worker => {
    const cloud = back()
    cloud.days[ENV] = cloud.days[ENV].map((q) => ({ ...q, errors: 0 }))
    Object.assign(spec(cloud), { looping: ['tracker'], health: 'degraded', looked })
    return able(cloud)
  }
  it('waits for the next look at its workers, a minute and not a quarter', async () => {
    const w = looping(LIVE - 2 * MINUTE)
    host = await app(w, { env: PHONE })
    // The look before it came stands still until there is another one.
    await host.mount('env', { id: ENV })
    await host.tick(10)
    expect(read(host, 'trouble')).toEqual(['#56 is back, as #58'])
    expect(read(host, 'fresh')).toEqual([
      'What was seen of its workers is from before it. iii cloud looks at them every minute.',
    ])
    expect(there(`back:${ENV}`)).toBe(false)
    Object.assign(spec(w.cloud), { looping: [], health: 'healthy', looked: undefined })
    await host.tick(MINUTE)
    expect(read(host, 'trouble')).toEqual(['It is well'])
  })
  it('fails at once by a look after it came, and since then only', async () => {
    const w = looping(NOW - 5_000)
    w.cloud.deaths = [...w.cloud.deaths, at(0, 15, 11, 40)]
    await env(w)
    expect(read(host, 'trouble')).toEqual(['tracker keeps running out of memory'])
    expect(times('how')).toEqual([at(0, 15, 11, 40)])
  })
  it('doesn’t take the restarts from before it for its own', async () => {
    await env(looping(NOW - 5_000))
    expect(read(host, 'trouble')).toEqual(['tracker keeps restarting'])
    expect(read(host, 'how').slice(1)).toEqual(['Failing'])
  })
})

describe('what can’t be told', () => {
  it('stays as it was said: it began in the very quarter in which this one was pushed', async () => {
    const cloud = back(world(), LIVE, {})
    cloud.days[ENV] = cloud.days[ENV].map((q, i) => ({ ...q, errors: i === 95 ? Math.round(q.requests / 5) : 0 }))
    cloud.day = { asOf: at(0, 15, 14), moved: 0 }
    await env(able(cloud))
    expect(read(host, 'trouble')).toEqual(['1 request in 5 fails'])
    host.dispose()
    // Counted before it came, it was there before it.
    cloud.day = { asOf: at(0, 15, 8), moved: 0 }
    await env(able(cloud))
    expect(read(host, 'trouble')).toEqual(['#58 is live'])
  })
  it('isn’t known where iii cloud stopped counting', async () => {
    const cloud = back(world(), at(0, 14, 40))
    cloud.days[ENV] = cloud.days[ENV].map((q, i) => (i > 93 ? { requests: 0, errors: 0 } : q))
    cloud.day = { asOf: at(0, 14, 39), moved: 0 }
    await env(able(cloud))
    expect(read(host, 'trouble')).toEqual(['It is up. Its requests aren’t counted now'])
  })
  it('is an agent’s to say where it watched: what came back after it keeps its words', async () => {
    const its = { deployment_id: 'dep-cour-prod-58' }
    await env(able(back(world(), at(0, 15, 6)), [cameBack({}, its)]))
    expect(read(host, 'how')[1]).toBe('Came back')
    expect(read(host, 'trouble')).toEqual(['A problem came back'])
    expect(there('fresh')).toBe(false)
    await host.mount('root')
    await host.tick(600)
    expect([tagged(host, 'changed:'), tagged(host, 'again:').length]).toEqual([[], 1])
  })
})

describe('the rule alone', () => {
  const FROM = at(0, 12)
  const Q = 15 * MINUTE
  const bars = (asOf: number, every: number, ...of: [number, number][]): Bars => ({
    from: FROM,
    every,
    requests: of.map(([n]) => n),
    errors: of.map(([, e]) => e),
    timed: null,
    quick: null,
    asOf,
  })
  const BAD: [number, number] = [600, 60]
  const t = (minutes: number) => FROM + minutes * MINUTE
  it('is only of the time, in every step of a quarter', () => {
    // Fails from 12:15 on; the version came at 12:38, in the quarter from 12:30.
    const live = t(38)
    const say = (asOf: number, ...own: [number, number][]) => {
      const { bad, due } = ownOf(bars(t(asOf), Q, [600, 0], BAD, BAD, ...own), live)
      return bad ? [bad.errors, bad.requests, (bad.from - FROM) / MINUTE] : due && (due - FROM) / MINUTE
    }
    expect(say(36)).toBe(60)
    expect(say(44)).toBe(60)
    expect(say(50, [100, 0])).toBe(60)
    expect(say(50, [100, 1])).toBe(60)
    expect(say(50, [100, 20])).toEqual([20, 100, 15])
    expect(say(60, [300, 0])).toBeNull()
    expect(say(60, [300, 30])).toEqual([30, 300, 15])
    expect(say(61, [300, 30], [0, 0])).toEqual([30, 300, 15])
    // Nobody came in the first whole one: it waits for no other.
    expect(say(59, [0, 0])).toBe(60)
    expect(ownOf(bars(t(60), Q, [600, 0], BAD, BAD, [0, 0]), live)).toMatchObject({
      bad: null,
      due: null,
      quiet: t(45),
    })
    expect(ownOf(bars(t(300), Q, BAD, BAD, BAD, ...Array(17).fill([0, 0])), live)).toMatchObject({ quiet: t(45) })
    // Somebody did, and the quarter goes on.
    expect(say(61, [0, 0], [9, 0])).toBe(75)
    // One in a hundred is a bad hour, and no failure: of its own it is well.
    expect(say(61, [600, 7], [30, 0])).toBeNull()
  })
  it('has what failed in the stretch it came in as before it where somebody went back for it', () => {
    // It began at 12:31, and #58 came at 12:40.
    const of = (asOf: number, ...own: [number, number][]) => bars(t(asOf), Q, [600, 0], [600, 0], [900, 120], ...own)
    const live = t(40)
    for (const b of [of(43), of(50, [300, 0]), of(59, [840, 0])]) {
      expect(ownOf(b, live, true)).toMatchObject({ bad: null, was: { errors: 120, from: t(30) }, due: t(60) })
      if (b.requests.length < 4) expect(ownOf(b, live)).toMatchObject({ bad: { errors: 120 }, due: null })
    }
    expect(ownOf(of(60, [900, 0]), live, true)).toMatchObject({ bad: null, was: null, due: null })
    expect(ownOf(of(50, [300, 60]), live, true).bad).toMatchObject({ errors: 60, requests: 300 })
  })
  it('has nothing for its own that a reading may have spread over it: the next quarter, from five minutes before it on', () => {
    const spread: [number, number] = [900, 60]
    for (const [live, first] of [
      [30, 45],
      [40, 45],
      [41, 60],
      [45, 60],
    ]) {
      const say = (asOf: number, ...own: [number, number][]) =>
        ownOf(bars(t(asOf), Q, [600, 0], BAD, BAD, ...own), t(live), true)
      expect(say(45), `${live}`).toMatchObject({ bad: null, due: t(first + 15) })
      const [bad, due] = first === 45 ? [{ errors: 60, requests: 900 }, null] : [null, t(75)]
      expect(say(59, spread), `${live}`).toMatchObject({ bad, due })
      expect(say(75, spread, [900, 0]), `${live}`).toMatchObject({ bad: null, due: null, quiet: null })
      expect(say(75, spread, [900, 90]).bad, `${live}`).toMatchObject({ errors: first === 45 ? 150 : 90 })
    }
  })
  it('takes none to fail that not one request got through', () => {
    const none: [number, number] = [600, 600]
    // 7 of the 15 minutes were its own. It is no count of its own.
    expect(ownOf(bars(t(45), Q, [600, 0], none, none), t(38)).guess).toBe(true)
    expect(ownOf(bars(t(50), Q, [600, 0], none, none, [200, 200]), t(38)).guess).toBe(false)
    // Once nobody came for a quarter those before it needn't have come evenly.
    expect(ownOf(bars(t(59), Q, [600, 0], none, none, [0, 0]), t(38)).guess).toBe(true)
    expect(ownOf(bars(t(60), Q, [600, 0], none, none, [0, 0]), t(38))).toMatchObject({ bad: null, quiet: t(45) })
    expect(ownOf(bars(t(45), Q, [600, 0], none, none), t(38)).bad).toMatchObject({
      errors: 600,
      requests: 600,
      from: t(15),
    })
    // Too few to say so, or none of its own yet.
    expect(ownOf(bars(t(39), Q, [600, 0], none, [170, 170]), t(38))).toMatchObject({ bad: null, due: t(60) })
    expect(ownOf(bars(t(37), Q, [600, 0], none, none), t(38))).toMatchObject({ bad: null, due: t(60) })
    // Its first minutes, and then it works.
    expect(ownOf(bars(t(50), Q, [600, 0], none, none, [200, 0]), t(38))).toMatchObject({ bad: null, due: t(60) })
  })
  it('waits by the hour no longer than by the quarter, and says then what was said', () => {
    const H = 60 * MINUTE
    const by = (asOf: number) => ownOf(bars(t(asOf), H, [2400, 0], [2400, 300], [600, 60]), t(128))
    expect(by(130)).toMatchObject({ bad: null, due: t(150) })
    expect(by(149)).toMatchObject({ bad: null, due: t(150) })
    expect(by(150).bad).toMatchObject({ errors: 360, requests: 3000 })
  })
  it('takes no newest minutes for a recovery in which as many fail', () => {
    // Too few failed in them to say by themselves that they are bad.
    const now = (errors: number) => ownOf(bars(t(62), Q, [600, 0], BAD, BAD, [900, 90], [40, errors]), t(38)).bad
    expect(now(4)).toMatchObject({ errors: 90, requests: 900 })
    expect(now(1)).toBeNull()
  })
  it('changes nothing for one that came before anything failed, nor where nothing serves', () => {
    const b = bars(t(45), Q, [600, 0], BAD, BAD)
    for (const live of [t(-600), t(3), t(10), null])
      expect(ownOf(b, live)).toMatchObject({ bad: { errors: 120, from: t(15) }, due: null })
    // It began with it, and some of the first quarter may be from before it: that isn't counted against it.
    for (const live of [t(11), t(15)])
      expect(ownOf(b, live)).toMatchObject({ bad: { errors: 60, from: t(15) }, due: null })
  })
})

describe('every page while it just changed', () => {
  it.each(ROOMS)('fits %s, and says no failing', async (name, room) => {
    host = await app(able(back()), { env: room })
    for (const [page, params] of PAGES) {
      const inst = await host.mount(page, params as never)
      await host.tick(600)
      expect(
        [
          ...host.errors,
          ...greedy(host),
          ...nameless(host),
          ...aside(host),
          ...crowded(host),
          ...(name === 'a phone' ? tight(host) : []),
        ],
        `${page} ${JSON.stringify(params)}`,
      ).toEqual([])
      if (params.id === ENV || page === 'root') expect(all()).not.toMatch(/Failing since|request in \d+ fails\b/)
      await host.unmount(inst)
    }
  })
})
