/** The first page: what needs me on a phone, everybody beside one of them on a fold, everybody's day on a desk. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, paths, read, tagged, type Worker, worker } from './fake'
import { at, HOUR, MINUTE, NOW, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(w: Worker = worker(world()), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('root')
  await host.tick(200)
  return w
}
const there = (tag: string) => host.findAll(tag).length > 0
const deck = () => host.deck.map((c) => [c.name, c.params])
const top = () => deck()[deck().length - 1]

describe('on a phone', () => {
  it('says how many need me, then each in one sentence with what to do', async () => {
    await open()
    expect(read(host, 'headline')).toEqual(['2 need you', 'One is failing, one waits. Five are well.'])
    expect(read(host, 'failing:cour-prod')).toEqual([
      'Failing',
      'production',
      'courier,',
      'since',
      'tracker keeps running out of memory',
      '#57',
      'It began 16 minutes after #57 went live. 1 request in 12 fails.',
      'Back to #56',
      'Look closer',
    ])
    expect(read(host, 'held:dep-supp-prod-88')).toEqual([
      'Waits for you',
      'production',
      'support,',
      '#88 needs a value for CHAT_WEBHOOK_SECRET',
      '#87 serves until then.',
      'Give the value',
      'Look closer',
    ])
    expect(read(host, 'going:dep-shop-prod-214')).toEqual([
      '#214 is going live on shop',
      'Retry warehouse-api with backoff',
    ])
  })

  it('lists every project with its environments, production first', async () => {
    await open()
    expect(read(host, 'project:shop')).toEqual([
      'shop',
      '183,265 requests',
      'production',
      '#214 is going live',
      '#212',
      'staging',
      'Well',
      '#213',
      'dev',
      'Well',
      '#211',
    ])
    expect(read(host, 'project:docs')).toContain('No requests counted')
    expect(read(host, 'env:cour-stg')).toContain('Stopped')
  })

  it('opens an environment, everyone’s day and what is where', async () => {
    await open()
    await host.press('env:shop-stg')
    expect(top()).toEqual(['env', { id: 'shop-stg' }])
    await host.back()
    await host.press('to-day')
    expect(top()?.[0]).toBe('day')
    await host.back()
    await host.press('to-versions')
    expect(top()?.[0]).toBe('versions')
  })

  it('says what production lacks, with how many commits, once nothing else goes there', async () => {
    const w = worker(world())
    w.cloud.deployments['shop-prod'] = w.cloud.deployments['shop-prod'].filter((d) => d.number !== 214)
    await open(w)
    const key = 'ready:shop-prod:dep-shop-stg-213'
    expect(read(host, key)).toContain('shop has 5 commits waiting in staging')
    expect(read(host, 'headline')[0]).toBe('2 need you')
    await host.press(`up:${key}`)
    expect(top()).toEqual(['up', { project: 'shop', from: 'shop-stg', to: 'shop-prod' }])
    expect(called(host, 'iii-cloud::promote')).toEqual([])
    await host.press(`versions:${key}`)
    expect(top()).toEqual(['versions', { project: 'shop' }])
  })
})

describe('on a desk', () => {
  const wide = { env: DESK }
  it('gives each environment a row, what needs me at its end', async () => {
    await open(worker(world()), wide)
    expect(tagged(host, 'line:')).toEqual([
      'cour-prod',
      'supp-prod',
      'shop-prod',
      'cour-stg',
      'docs-prod',
      'shop-stg',
      'shop-dev',
      'supp-stg',
    ])
    expect(read(host, 'does:cour-prod')).toContain('Back to #56')
    expect(read(host, 'does:shop-prod')).toContain('#214 is starting the workers')
    expect(read(host, 'line:cour-prod')).toContain('Memory of tracker, of 1 GiB')
    // The memory is read where a worker restarts, and nowhere else.
    expect(paths(host).filter((p) => p.endsWith('/machines/usage'))).toEqual([
      '/teams/team-acme/environments/cour-prod/machines/usage',
    ])
  })

  it('starts one that is stopped, only where the worker can write', async () => {
    const w = await open(worker(world()), wide)
    await host.press('start:cour-stg')
    expect(JSON.stringify(w.cloud.writes)).toContain('cour-stg/machines/start')
    host.dispose()
    await open(worker(world(), { without: new Set(['iii-cloud::api::write']) }), wide)
    expect(tagged(host, 'start:')).toEqual([])
    expect(there('does:cour-stg')).toBe(true)
  })

  it('groups them by project and by environment', async () => {
    await open(worker(world()), wide)
    await host.select('order', 1)
    expect(tagged(host, 'group:')).toEqual(['courier', 'docs', 'shop', 'support'])
    await host.select('order', 2)
    expect(tagged(host, 'group:')).toEqual(['production', 'staging', 'dev'])
  })

  it('moves one clock in every row with a tap on one bar', async () => {
    await open(worker(world()), wide)
    expect(host.prop('bars:shop-stg', 'selected') ?? null).toBeNull()
    await host.select('bars:shop-prod:failed', 5)
    for (const id of ['cour-prod', 'supp-prod', 'shop-stg']) expect(host.prop(`bars:${id}`, 'selected')).toBe(5)
    await host.press('open:cour-prod')
    expect(top()?.[1]).toMatchObject({ id: 'cour-prod', at: at(0, 9, 15) + 5.5 * 15 * MINUTE })
  })

  it('shows as many hours as asked', async () => {
    await open(worker(world()), wide)
    const n = () => (host.prop('bars:shop-stg', 'series') as number[]).length
    expect(n()).toBe(24)
    await host.select('hours', 0)
    expect(n()).toBe(12)
    await host.select('hours', 3)
    expect(n()).toBe(96)
  })

  it('says who changed something, and what', async () => {
    await open(worker(world()), wide)
    expect(read(host, 'change-said')).toEqual(['Ana', 'shop production: Sent #214'])
    await host.select('people', 'Leo', 'a4')
    expect(read(host, 'change-said')).toEqual(['Leo', 'courier production: Sent #57'])
  })
})

describe('on a fold', () => {
  it('opens the one that asks the most beside everybody', async () => {
    await open(worker(world()), { env: FOLD })
    expect(read(host, 'trouble')).toEqual(['tracker keeps running out of memory'])
    await host.press('env:shop-stg')
    expect(read(host, 'trouble')).toEqual(['It is well'])
    expect(host.deck).toHaveLength(1)
  })
})

describe('what is read', () => {
  it('names its team and its environment, and never the project in use', async () => {
    await open()
    await host.tick(5 * MINUTE)
    for (const p of paths(host)) expect(p).toMatch(/^\/teams\/team-acme\/(projects|environments)\//)
    const used = host.requests.filter((r) => /project::use|project::resolve|api::write/.test(JSON.stringify(r.args)))
    expect(used).toEqual([])
  })

  it('stops when nobody looks, and starts again with what grew old', async () => {
    await open()
    const n = () => paths(host).length
    await host.env({ visible: false })
    await host.tick(1000)
    const before = n()
    await host.tick(HOUR)
    expect(n()).toBe(before)
    await host.env({ visible: true })
    await host.tick(200)
    expect(n()).toBeGreaterThan(before)
  })

  it('stops for a page that another one covers', async () => {
    await open()
    await host.press('to-day')
    await host.tick(200)
    const activity = () => paths(host).filter((p) => p.endsWith('/commits')).length
    const before = activity()
    await host.tick(10 * MINUTE)
    // Only the first page asks for commits: it is under this one.
    expect(activity()).toBe(before)
  })

  it('says since when, and after what, only once the whole answer is here', async () => {
    const w = worker(world())
    const { answer } = await import('./world')
    const late: (() => void)[] = []
    w.more['iii-cloud::api'] = (p) => {
      const said = answer(w.cloud, 'GET', String(p.path), (p.query ?? {}) as never)
      return String(p.path).endsWith('/health') ? new Promise((done) => late.push(() => done(said as never))) : said
    }
    await open(w)
    const card = () => read(host, 'failing:cour-prod')
    // By the quarter alone it began at 14:00, six minutes after #57: it was at 14:10.
    expect(card()).toContain('tracker keeps restarting')
    expect(card()).toContain('1 request in 12 fails.')
    expect(card()).not.toContain('since')
    expect(card().join(' ')).not.toMatch(/It began|after #57/)
    for (const go of late.splice(0)) go()
    await host.tick(50)
    expect(card()).toContain('since')
    expect(card()).toContain('It began 16 minutes after #57 went live. 1 request in 12 fails.')
  })
  it('asks four things at a time at most', async () => {
    const w = worker(world())
    let flying = 0
    let most = 0
    const waiting: (() => void)[] = []
    const { answer } = await import('./world')
    w.more['iii-cloud::api'] = (p) => {
      flying++
      most = Math.max(most, flying)
      return new Promise((done) =>
        waiting.push(() => {
          flying--
          done(answer(w.cloud, 'GET', String(p.path), (p.query ?? {}) as never) as never)
        }),
      )
    }
    host = await app(w, { env: DESK })
    await host.mount('root')
    for (let i = 0; i < 60; i++) {
      waiting.shift()?.()
      await host.tick(5)
    }
    expect(most).toBe(4)
    expect(read(host, 'headline')[0]).toBe('2 need you')
  })

  it('hears that something changed, and reads it once for a burst of news', async () => {
    const w = await open()
    const n = () => paths(host).filter((p) => p.endsWith('/projects/summary')).length
    const before = n()
    w.cloud.projects[1].envs[1].health = 'down'
    for (let i = 0; i < 5; i++) await host.emitObserved('iii-cloud::on-change', { kind: 'deploy' })
    await host.tick(1000)
    expect(n()).toBe(before + 1)
    expect(read(host, 'headline')[0]).toBe('3 need you')
  })
})

describe('when it can’t be read', () => {
  it('keeps what was there, says how old it is and why', async () => {
    const w = await open()
    w.cloud.refused['/projects/summary'] = { status: 503, code: 'DOWN', message: 'x' }
    await host.tick(31_000)
    expect(read(host, 'silent')).toEqual([
      'Couldn’t read Acme: iii cloud has a problem of its own',
      'What is here was read',
      'Try again',
    ])
    expect(host.find('silent').slots && JSON.stringify(host.find('silent'))).toContain(String(NOW).slice(0, 7))
    expect(read(host, 'headline')[0]).toBe('2 need you')
    delete w.cloud.refused['/projects/summary']
    await host.press('again')
    await host.tick(200)
    expect(there('silent')).toBe(false)
  })

  it('waits longer after each failure', async () => {
    const w = await open()
    w.cloud.refused['/projects/summary'] = { status: 503, code: 'DOWN', message: 'x' }
    const n = () => paths(host).filter((p) => p.endsWith('/projects/summary')).length
    const before = n()
    await host.tick(30 * MINUTE)
    // 30 s, 5, 10, 20… and five minutes at most: a dozen, not sixty.
    expect(n() - before).toBeLessThan(15)
  })

  it('says that the engine is away, and goes on when it is back', async () => {
    await open()
    await host.env({ online: false })
    expect(read(host, 'offline')[0]).toBe('This is from before')
    const before = paths(host).length
    await host.tick(10 * MINUTE)
    expect(paths(host).length).toBe(before)
    await host.env({ online: true })
    await host.tick(200)
    expect(there('offline')).toBe(false)
    expect(paths(host).length).toBeGreaterThan(before)
  })

  it('says what it could not read at first, with a way to try again', async () => {
    const w = worker(world())
    w.cloud.refused['/projects/summary'] = { status: 0, code: 'CLOUD_UNREACHABLE', message: 'x' }
    await open(w)
    expect(read(host, 'error')).toEqual(['Couldn’t read your projects', 'iii cloud can’t be reached.', 'Try again'])
    w.cloud.refused = {}
    await host.press('retry')
    await host.tick(200)
    expect(read(host, 'headline')[0]).toBe('2 need you')
  })
})
