/** The environment cut open, on screen: the rooms, one of them, a worker, and what is held. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, hold, PHONE, paths, read, tagged, type Worker, worker } from './fake'
import { mended } from './hands'
import { giveInside, type Inside, inside, SECRET } from './inside'
import { iso, type Json, MINUTE, NOW, status, TEAM, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  const all = JSON.stringify([host.tree(), host.toasts, host.logs, host.clipboard]).replaceAll('"$item"', '')
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
  expect(all).not.toContain(SECRET)
  expect(all).not.toMatch(/0\.25x|0\.5x|\b[124]x\b|[$€£]|\bplan\b/i)
})
async function open({
  of = inside(),
  env = {},
  id = 'cour-prod',
  w = giveInside(worker(world()), of),
  page = 'machines',
  ...params
}: {
  of?: Inside
  env?: Json
  id?: string
  w?: Worker
  page?: string
  group?: string
} = {}) {
  host = await app(w, { env })
  await host.mount(page, { id, ...params })
  await host.tick(400)
  return w
}
const there = (tag: string) => host.findAll(tag).length > 0
const said = () => host.toasts.map((t) => t.text)
const sent = () =>
  called(host, 'iii-cloud::api::write').map((p) => [
    p.method,
    String(p.path).split('/machines/')[1],
    p.body,
    p.if_match,
  ])
const V1 = '0000000000000001'

describe('a machine that filled up until another version went live', () => {
  const after = () => giveInside(worker(mended()), inside())
  it.each([
    ['a phone', PHONE],
    ['a foldable', FOLD],
    ['a desk', DESK],
  ])('is told as what was, and nothing is pushed for it: %s', async (_, env) => {
    await open({ env, w: after() })
    expect(read(host, 'house-title')).toEqual(['tracker’s machine filled up 4 times, until #58'])
    expect(read(host, 'house-why')).toEqual(['Group live. Since #57 went live, until #58, all out of memory'])
    expect(read(host, 'full:live')).toEqual(['38% of 1 GiB'])
    expect([host.prop('left:live', 'visible'), host.prop('room:live', 'tone')]).toEqual([false, undefined])
    expect(read(host)).not.toContain('More memory')
    host.dispose()
    await open({ env, w: after(), page: 'machine', group: 'live' })
    expect(read(host, 'room-title')).toEqual(['4 restarts in 34 minutes'])
    expect(read(host, 'room-figures').join(' ')).not.toContain('more every minute')
    // It may hang for another reason: a restart is there, and is no more than there.
    expect([there('restart'), there('hand'), there('size')]).toEqual([true, false, true])
    expect(read(host, 'room-does')).toEqual(['Restart tracker'])
    expect(host.prop('restart', 'kind')).toBe('outline')
    expect(read(host, 'restart-does')).toEqual(['tracker starts again, with what it keeps in memory lost.'])
    host.dispose()
    // Any other of it is started again as before.
    await open({ env, w: after(), page: 'machine', group: 'app' })
    expect(there('restart')).toBe(true)
  })
})

describe('the building', () => {
  it('has a room for each group, how full it is, and what it keeps below', async () => {
    await open()
    expect(read(host, 'house-title')).toEqual(['tracker’s machine keeps filling up'])
    expect(read(host, 'house-why')).toEqual(['Group live. Since #57 went live, all out of memory'])
    expect(tagged(host, 'room:')).toEqual(['app', 'live', 'iii', 'iii-cron'])
    expect(tagged(host, 'worker:')).toEqual(['api', 'notify', 'tracker', 'http', 'database', 'state', 'cron'])
    expect(read(host, 'full:app')[0]).toMatch(/^4\d% of 1 GiB$/)
    expect(read(host, 'left:live')[0]).toMatch(/^full (in \d+ min|any moment)$/)
    expect(host.prop('left:app', 'visible')).toBe(false)
    expect(read(host, 'room:iii')[0]).toBe('iii’s own')
    expect(read(host, 'cellar')).toEqual(expect.arrayContaining(['Postgres', '640 MiB', '11 open', 'Redis', '128 MiB']))
  })
  it('shows the rooms at the moment that is pressed on the day', async () => {
    await open()
    await host.select('requests:failed', 4)
    await host.tick(200)
    expect(host.prop('left:live', 'visible')).toBe(false)
    await host.press('to-now')
    expect(read(host, 'left:live')[0]).toMatch(/^full/)
  })
  it('makes the bigger machine the higher room', async () => {
    const of = inside()
    of.machines['cour-prod'].groups[1].size = '4x'
    of.machines['cour-prod'].groups[1].runs = '4x'
    await open({ of })
    expect(Number(host.prop('memory:live', 'height'))).toBeGreaterThan(Number(host.prop('memory:app', 'height')))
  })
  it('of one that is stopped is empty, and starts', async () => {
    await open({ id: 'cour-stg' })
    expect(read(host, 'house-title')).toEqual(['Nobody is in'])
    expect(there('sky')).toBe(false)
    expect(there('start')).toBe(true)
    expect(read(host, 'house-hint')[0]).toMatch(/^What it keeps stays/)
    // Whatever was read before it stopped, nobody is in now.
    expect(read(host, 'full:app')).toEqual(['1 GiB'])
    expect(tagged(host, 'memory:')).toEqual([])
    expect(host.prop('worker:api', 'icon')).toBe('circle')
    expect(host.prop('foot', 'visible')).toBe(false)
    host.dispose()
    // iii cloud restarts nothing that is stopped.
    await open({ id: 'cour-stg', page: 'machine', group: 'app' })
    expect([there('restart'), there('size')]).toEqual([false, false])
    expect(read(host, 'room-stopped')[0]).toMatch(/^It is stopped\./)
  })
  it('says so without a worker, and when it can’t be read', async () => {
    const of = inside()
    of.machines['docs-prod'] = { ...of.machines['cour-prod'], groups: [] }
    await open({ of, id: 'docs-prod' })
    expect(there('no-machines')).toBe(true)
    host.dispose()
    await open({ id: 'docs-prod' })
    // Its requests aren't counted: there is no day to press.
    expect(read(host, 'house-hint')).toEqual(['Press a worker to see who it talks to.'])
    host.dispose()
    const cloud = world()
    cloud.refused['/machines'] = { status: 503, code: 'UNAVAILABLE', message: 'busy' }
    await open({ w: giveInside(worker(cloud), of) })
    expect(read(host, 'machines-failed')).toContain('iii cloud has a problem of its own.')
  })
})

describe('a room', () => {
  const one = (more = {}) => open({ page: 'machine', group: 'live', ...more })
  it('opens by itself on a phone, and beside the building where there is room', async () => {
    await open()
    await host.press('room:app')
    expect(host.deck.at(-1)).toMatchObject({ name: 'machine', params: { id: 'cour-prod', group: 'app' } })
    host.dispose()
    for (const env of [FOLD, DESK]) {
      await open({ env })
      // The one that fills is open until another is picked.
      expect(read(host, 'room-name')).toEqual(['live, with tracker'])
      await host.press('room:app')
      expect(read(host, 'room-name')).toEqual(['app, with api and notify'])
      expect(read(host, 'room-title')[0]).toMatch(/^At most \d+% full$/)
      host.dispose()
    }
    await one()
  })
  it('says what these hours would have been with another size, and gives it when it is held', async () => {
    await one()
    expect(read(host, 'room-title')).toEqual(['6 restarts in 56 minutes'])
    expect(there('resize')).toBe(false)
    await host.slide('size', [2])
    expect(read(host, 'would')[0]).toMatch(/^With 2 GiB it would have been about \d times? instead of 6\. It helps/)
    expect(read(host, 'what-then')[0]).toMatch(/^#57 takes it at once, without a restart/)
    await hold(host, 'resize', 200)
    expect(sent()).toEqual([])
    await hold(host, 'resize')
    await host.tick(300)
    expect(sent()).toEqual([['PATCH', 'groups/live', { size: '1x' }, V1]])
    expect(said()).toEqual(['live gets 2 GiB on courier production'])
    expect(read(host, 'room-change')).toEqual(['It takes 2 GiB now'])
    expect(there('resize')).toBe(false)
  })
  it('sends nothing when somebody changed the machines meanwhile', async () => {
    const of = inside()
    await one({ of })
    await host.slide('size', [3])
    of.machines['cour-prod'].version++
    await hold(host, 'resize')
    await host.tick(300)
    expect(sent()).toEqual([])
    expect(said()).toEqual(['Somebody changed its machines meanwhile. Nothing was sent.'])
  })
  it('of a team that may have no more says who to ask, and nothing else', async () => {
    const w = giveInside(worker(world()), inside())
    w.more['iii-cloud::api::write'] = () => ({
      status: 409,
      body: { error: { code: 'PLAN_LIMIT_REACHED', message: 'Your plan allows 4 GiB. Upgrade to have more.' } },
    })
    await one({ w })
    await host.slide('size', [4])
    await hold(host, 'resize')
    await host.tick(300)
    expect(said()).toEqual(['live keeps its size: Ask an owner of the team'])
  })
  it('follows a change until it is there, and says when it isn’t', async () => {
    const of = inside()
    const live = of.machines['cour-prod'].groups[1]
    live.more.operation = { generation: 'a', state: 'applying', requested_size: '1x', applied_size: null }
    await one({ of })
    expect(read(host, 'room-change')).toEqual(['It takes 2 GiB now'])
    live.more.operation = { generation: 'a', state: 'failed', requested_size: '1x', applied_size: null, message: 'no' }
    await host.tick(6000)
    expect(read(host, 'room-change')).toEqual(['It didn’t take 2 GiB, and goes on with 1 GiB.'])
    live.more.operation = null
    live.more.waiting_for_machine = true
    await host.tick(31_000)
    expect(read(host, 'room-change')[0]).toMatch(/^No machine has room/)
  })
  it('restarts when it is held, and says what is lost', async () => {
    await one()
    expect(read(host, 'restart-does')).toEqual(['tracker starts again, with what it keeps in memory lost.'])
    await hold(host, 'restart')
    await host.tick(300)
    expect(sent()).toEqual([['POST', 'groups/live/restart', undefined, undefined]])
    expect(said()).toEqual(['live restarts on courier production'])
  })
  it('of iii’s own has no size to set, and restarts the engine', async () => {
    await one({ group: 'iii' })
    expect(there('size')).toBe(false)
    expect(read(host, 'room-own')).toHaveLength(1)
    await hold(host, 'restart')
    await host.tick(300)
    expect(sent().map((s) => s[1])).toEqual(['engine/restart'])
    await host.press('groups:3')
    expect(there('restart')).toBe(false)
  })
  it('is only read by who may not change it', async () => {
    const as = (role: string): Json =>
      status({ connection: { ...(status().connection as Json), teams: [{ ...TEAM, role }] } })
    await one({ w: giveInside(worker(world(), { status: as('developer') })) })
    expect([there('size'), there('restart')]).toEqual([false, false])
    expect(read(host, 'cant-change')).toEqual([
      'Only an owner or an admin changes production’s machines. Ask an owner of the team.',
    ])
  })
})

describe('a worker', () => {
  const talking = (): Worker => {
    const w = giveInside(worker(world()), inside())
    const api = w.more['iii-cloud::api']
    const line = (ago: number, who: string, trace: string | null, level: string, message: string): Json => ({
      time: iso(NOW - ago * MINUTE),
      source: 'worker',
      deployment_id: null,
      group: null,
      worker: who,
      level,
      message,
      trace_id: trace,
    })
    w.more['iii-cloud::api'] = (p, h) =>
      String(p.path).endsWith('/logs')
        ? {
            status: 200,
            body: {
              lines: [
                line(1, 'tracker', 'aa01', 'error', 'no memory left for the route \u202Eof 7731'),
                line(1.1, 'api', 'aa01', 'info', 'GET /parcels/7731'),
                line(2, 'tracker', 'aa02', 'info', 'kept 1,962 routes'),
                line(2.1, 'api', 'aa02', 'info', 'GET /parcels/7698'),
                line(3, 'notify', 'aa03', 'info', 'sent'),
              ],
              next_cursor: null,
            },
          }
        : api(p, h)
    return w
  }
  it('says who it talks to and what it said, and reads the log only then', async () => {
    const w = talking()
    await open({ w, env: DESK })
    const logs = () => paths(host).filter((p) => p.endsWith('/logs')).length
    const before = logs()
    await host.press('worker:tracker')
    await host.tick(300)
    expect(logs()).toBe(before + 1)
    expect(read(host, 'worker-is')).toEqual(['in live, alone. 6 restarts'])
    expect(tagged(host, 'talk:')).toEqual(['api'])
    expect(read(host, 'talk:api')).toEqual(['api', '2 requests, 1 failed'])
    expect(read(host, 'said')).toEqual(['IT SAID', 'no memory left for the route of 7731', 'kept 1,962 routes'])
    expect(host.prop('worker:api', 'icon')).toBe('arrow-left-right')
    expect(host.prop('worker:notify', 'icon')).not.toBe('arrow-left-right')
    await host.press('worker-log')
    expect(host.deck.at(-1)).toMatchObject({ name: 'logs', params: { id: 'cour-prod', worker: 'tracker' } })
  })
  it('moves to another room with the next deploy, held', async () => {
    await open({ env: DESK })
    await host.press('worker:tracker')
    await host.press('move:app')
    expect(read(host, 'move-does')).toEqual([
      'tracker is in app from the next deploy on. live has nobody left then, and goes away. Until then nothing changes.',
    ])
    await hold(host, 'move-it')
    await host.tick(300)
    expect(sent()).toEqual([['PATCH', 'groups/app', { workers: ['api', 'notify', 'tracker'] }, V1]])
    expect(said()).toEqual(['tracker is in app from the next deploy of courier production on'])
  })
  it('of iii’s own moves nowhere', async () => {
    await open({ env: DESK })
    await host.press('worker:http')
    expect(there('move')).toBe(false)
    expect(there('worker-told')).toBe(false)
  })
  it('closes when it isn’t there any more', async () => {
    const of = inside()
    await open({ of })
    await host.press('worker:tracker')
    expect(there('worker-view')).toBe(true)
    of.machines['cour-prod'].groups.splice(1, 1)
    await host.tick(31_000)
    expect(there('worker-view')).toBe(false)
  })
})

it('has its tab, in sight on a phone', async () => {
  await open({ id: 'shop-prod' })
  expect((host.prop('tabs', 'options') as string[])[Number(host.prop('tabs', 'selected'))]).toBe('Machines')
  // The strip opens at its other end, where this one is.
  expect(host.prop('tabs-scroll', 'at')).toBe(1)
})
