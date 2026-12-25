/**
 * What isn't known isn't well: the sentence that says how everybody is, on the first page, on an environment's own
 * and on Home, when something fails quietly, is only partly up, is old, or was never read.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, DESK, FOLD, PHONE, read, tagged, type Worker, worker } from './fake'
import { at, calm, HOUR, type Json, MINUTE, NOW, status, TEAM, type World } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const ROOMS = [PHONE, FOLD, DESK]
async function open(w: Worker, page: string, params: Json = {}, env: Json = PHONE) {
  host = await app(w, { env })
  await host.mount(page, params as never)
  await host.tick(500)
}
const CELLS = { S: { size: 'S', w: 170, h: 118 }, M: { size: 'M', w: 352, h: 118 } } as const
async function widget(w: Worker, size: keyof typeof CELLS) {
  host = await app(w, {})
  await host.mountWidget('needs', {}, CELLS[size])
  await host.tick(600)
  return read(host, 'home-needs')
}
const docs = (w: World) => w.projects[3].envs[0]
const BROKE = { status: 500, code: 'INTERNAL', message: 'Something broke.' }
/** docs has four requests in each quarter of an hour, and all of them fail. */
function failing(): World {
  const w = calm()
  w.days['docs-prod'] = Array.from({ length: 96 }, () => ({ requests: 4, errors: 4 }))
  return w
}
/** A second team whose projects are refused from the start. */
function twoTeams(): Worker {
  const w = worker(calm())
  const labs = { ...TEAM, id: 'team-labs', name: 'Labs', slug: 'labs' }
  w.status = status({ connection: { ...(status().connection as Json), teams: [TEAM, labs] } })
  w.cloud.refused['/teams/team-labs/projects/summary'] = BROKE
  return w
}

describe('iii cloud stopped looking', () => {
  // Its own times are all there is to tell it by, and they stand still: a device's clock may be hours away.
  const still = (w: World, looked = NOW - MINUTE): World => {
    for (const p of w.projects) for (const e of p.envs) e.looked = looked
    w.counted = NOW - 4 * MINUTE
    return w
  }
  it.each([0, 3 * HOUR, -3 * HOUR])('isn’t well any more after ten minutes, by a clock %s ms away', async (away) => {
    const w = worker(still(calm()))
    host = await app(w, { env: PHONE, now: NOW + away })
    await host.mount('root')
    await host.tick(9 * MINUTE)
    expect(read(host, 'headline')).toEqual(['Nothing needs you', 'Everything that is live answers.'])
    await host.tick(3 * MINUTE)
    expect(read(host, 'headline')).toEqual(['courier production and 6 more can’t be read'])
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(500)
    expect(read(host, 'state')).not.toContain('It is well')
    // It looks again.
    still(w.cloud, NOW + 13 * MINUTE)
    await host.tick(MINUTE)
    expect(read(host, 'state')).toContain('It is well')
  })
  it('and is well all the time while it looks', async () => {
    await open(worker(calm()), 'env', { id: 'cour-prod' })
    await host.tick(25 * MINUTE)
    expect(read(host, 'state')).toContain('It is well')
  })
})

describe('the headline of the first page', () => {
  it.each(ROOMS)('is calm when all of it was read and is well, $width wide', async (env) => {
    await open(worker(calm()), 'root', {}, env)
    expect(read(host, 'headline')).toEqual(['Nothing needs you', 'Everything that is live answers.'])
  })
  it.each(ROOMS)('needs a person when a few requests come and all of them fail, $width wide', async (env) => {
    await open(worker(failing()), 'root', {}, env)
    expect(read(host, 'headline')).toEqual(['1 needs you', 'One is failing. Six are well.'])
    expect(read(host)).toContain('Every request fails')
  })
  it.each(ROOMS)('needs a person when production is only partly up, $width wide', async (env) => {
    const w = calm()
    docs(w).health = 'degraded'
    await open(worker(w), 'root', {}, env)
    expect(read(host, 'headline')).toEqual(['1 needs you', 'One is partly up. Six are well.'])
  })
  it.each(ROOMS)('names a team that was never read, $width wide', async (env) => {
    await open(twoTeams(), 'root', {}, env)
    expect(read(host, 'headline')).toEqual(['Labs can’t be read', 'Nothing else needs you.'])
  })
  it('counts at least those it knows of, and names the team that was never read', async () => {
    const w = twoTeams()
    docs(w.cloud).health = 'degraded'
    await open(w, 'root')
    expect(read(host, 'headline')).toEqual([
      'At least 1 needs you',
      'One is partly up. Six are well. Labs can’t be read.',
    ])
  })
  it('says nothing is well where iii cloud doesn’t know the health', async () => {
    const w = calm()
    for (const p of w.projects) for (const e of p.envs) if (e.status !== 'stopped') e.health = null
    await open(worker(w), 'root')
    expect(read(host, 'headline')).toEqual(['courier production and 6 more can’t be read'])
    expect(read(host)).not.toContain('Well')
  })
  it('says when the last look at one was hours ago, or its requests stopped being counted', async () => {
    const w = calm()
    docs(w).looked = NOW - 3 * HOUR
    await open(worker(w), 'root')
    expect(read(host, 'headline')[0]).toBe('docs production can’t be read')
    host.dispose()
    const uncounted = calm()
    uncounted.counted = NOW - 3 * HOUR
    await open(worker(uncounted), 'root')
    expect(read(host, 'headline')).toEqual(['The requests of Acme can’t be read', 'Nothing else needs you.'])
    expect(read(host)).toContain('Up. Its requests aren’t counted now')
    expect(read(host)).not.toContain('Well')
    await host.mount('env', { id: 'docs-prod' } as never)
    await host.tick(500)
    expect(read(host, 'trouble')).toEqual(['It is up. Its requests aren’t counted now'])
  })
  it('says how old it is once iii cloud stops answering', async () => {
    const w = worker(calm())
    await open(w, 'root')
    w.cloud.refused['/projects/summary'] = BROKE
    await host.tick(4 * MINUTE)
    expect(read(host, 'headline')[0]).toBe('Nothing needs you')
    await host.tick(16 * MINUTE)
    expect(read(host, 'headline')[0]).toMatch(/^Acme was last read \d+ minutes ago$/)
    expect(read(host, 'headline')[1]).toBe('Nothing needed you then.')
  })
})

describe('the widget of what needs a person', () => {
  it('says the same as the page, at every size', async () => {
    expect(await widget(worker(calm()), 'S')).toEqual(['Nothing needs you'])
    host.dispose()
    expect(await widget(worker(calm()), 'M')).toEqual(['Nothing needs you', 'Everything that is live answers.'])
    host.dispose()
    expect(await widget(worker(failing()), 'S')).toEqual(['1', 'needs you', 'docs'])
    host.dispose()
    const w = calm()
    docs(w).health = 'degraded'
    expect(await widget(worker(w), 'S')).toEqual(['1', 'needs you', 'docs'])
    host.dispose()
    expect((await widget(worker(w), 'M')).slice(0, 2)).toEqual(['docs production', 'Not every worker is ready'])
  })
  it('names a team that was never read, and isn’t marked as well', async () => {
    expect(await widget(twoTeams(), 'S')).toEqual(['Labs can’t be read'])
    expect(JSON.stringify(host.tree())).not.toContain('"Well"')
    host.dispose()
    expect(await widget(twoTeams(), 'M')).toEqual(['Labs can’t be read', 'Nothing else needs you.'])
  })
  it('counts at least those it knows of', async () => {
    const w = twoTeams()
    docs(w.cloud).health = 'degraded'
    expect(await widget(w, 'S')).toEqual(['1+', 'needs you', 'docs'])
  })
})

describe('an environment’s own page', () => {
  it('doesn’t say that it is well when most of a few requests fail', async () => {
    await open(worker(failing()), 'env', { id: 'docs-prod' })
    expect(read(host, 'trouble')).toEqual(['Every request fails'])
  })
  it('doesn’t say that it is well where nobody knows, and tells its requests beside it', async () => {
    const w = calm()
    for (const e of w.projects[2].envs) e.health = null
    await open(worker(w), 'env', { id: 'shop-prod' })
    expect(read(host, 'trouble')).toEqual(['iii cloud doesn’t say how it is'])
    expect(tagged(host, 'requests').length).toBeGreaterThan(0)
  })
})

describe('everyone’s day', () => {
  const title = async (w: World, change: (w: Worker) => void = () => {}) => {
    const of = worker(w)
    change(of)
    await open(of, 'day')
    return read(host, tagged(host, 'quiet').length || host.findAll('quiet').length ? 'quiet' : 'stories')
  }
  const errors = (w: World, some: number) => {
    for (const e of Object.keys(w.days)) w.days[e] = w.days[e].map((q, i) => ({ ...q, errors: i === 40 ? some : 0 }))
    return w
  }
  it('was quiet only where nothing failed', async () => {
    expect(await title(errors(calm(), 0))).toEqual(['A quiet day: no request failed.'])
    host.dispose()
    expect(await title(errors(calm(), 1))).toEqual(['Nothing stands out.'])
  })
  it('wasn’t while a worker keeps restarting, though no request failed', async () => {
    const w = errors(calm(), 0)
    Object.assign(w.projects[0].envs[0], { looping: ['tracker'], health: 'degraded' })
    w.deaths = [at(0, 14, 55), at(0, 15, 6)]
    expect(await title(w)).toEqual(['courier production is failing.'])
  })
  it('is no more than what was read', async () => {
    const w = errors(calm(), 0)
    docs(w).looked = NOW - HOUR
    expect(await title(w)).toEqual(['Nothing stands out in what was read.'])
  })
  it('has a story for the few that all fail', async () => {
    expect((await title(failing()))[0]).toBe('docs fails since')
  })
})
