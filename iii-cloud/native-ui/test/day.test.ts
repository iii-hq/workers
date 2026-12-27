/** Everybody's day: every environment on one clock. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, FOLD, read, tagged, type Worker, worker } from './fake'
import { at, MINUTE, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function open(w: Worker = worker(world()), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('day')
  await host.tick(200)
  return w
}

describe('everyone’s day', () => {
  it('names the day of what began before today, there and on the first page', async () => {
    const w = worker(world())
    w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q) => ({ ...q, requests: 600, errors: 590 }))
    const times = (tag: string) =>
      host
        .findAll({ type: 'Timestamp' } as never, { within: host.find(tag).id })
        .map((n) => [n.props?.at, n.props?.style])
    await open(w)
    const began = at(-1, 15, 15)
    expect(times('stories')).toEqual([
      [began, 'dateTime'],
      [at(0, 10, 45), 'time'],
    ])
    expect(read(host, 'stories')).toEqual(['courier fails since', 'shop had a bad hour at'])
    host.dispose()
    const early = worker(world())
    early.cloud.days['shop-prod'] = early.cloud.days['shop-prod'].map((_, i) => ({
      requests: 600,
      errors: i >= 4 && i < 8 ? 300 : 0,
    }))
    await open(early)
    expect(read(host, 'stories')).toEqual(['courier fails since', 'shop had a bad hour on'])
    host.dispose()
    host = await app(w)
    await host.mount('root')
    await host.tick(200)
    expect(times('failing:cour-prod')).toContainEqual([began, 'dateTime'])
  })
  it('begins with what happened, and has a lane for each, the worst first', async () => {
    await open()
    expect(read(host, 'stories')).toEqual(['courier fails since', 'shop had a bad hour at'])
    expect(tagged(host, 'lane:')).toEqual([
      'cour-prod',
      'supp-prod',
      'shop-prod',
      'cour-stg',
      'docs-prod',
      'shop-stg',
      'shop-dev',
      'supp-stg',
    ])
    expect(read(host, 'lane:docs-prod')).toEqual(['docs', 'production', '#31', 'visits not counted'])
    expect(read(host, 'lane:cour-stg')).toEqual(['courier', 'staging', '#55', 'Stopped'])
  })

  it('moves the clock in every lane at once, and says what each had then', async () => {
    await open()
    await host.press(`story:cour-prod@${at(0, 14)}`)
    for (const id of ['cour-prod', 'shop-prod', 'supp-stg']) expect(host.prop(`bars:${id}`, 'selected')).toBe(91)
    expect(read(host, 'lane:cour-prod')).toContain('60 of 1,151 failed')
    expect(read(host, 'then')).toEqual([
      'courier',
      'production',
      // docs is a site of files: nobody counts its visits, so nobody says that none failed.
      '60 of 1,151 failed. Nobody else that is counted failed.',
      '#57 served',
    ])
    await host.press('to-now')
    expect(host.prop('bars:shop-prod', 'selected') ?? null).toBeNull()
    expect(read(host, 'then')).toContain('#57 serves')
  })

  it('shows the whole day for a story older than the hours on screen', async () => {
    const w = worker(world())
    await open(w)
    await host.select('hours', 0)
    expect((host.prop('bars:shop-stg', 'series') as number[]).length).toBe(24)
    // The bad hour of shop is inside the six hours; make it older.
    w.cloud.days['shop-prod'] = w.cloud.days['shop-prod'].map((q, i) => ({
      ...q,
      errors: i >= 40 && i < 44 ? Math.max(5, Math.round(q.requests * 0.2)) : 0,
    }))
    await host.tick(6 * MINUTE)
    await host.press(`story:shop-prod@${at(-1, 15, 15) + 40 * 15 * MINUTE}`)
    expect((host.prop('bars:shop-stg', 'series') as number[]).length).toBe(96)
    expect(read(host, 'then')[0]).toBe('shop')
  })

  it('tells of what fails as going on while only the projects count it, by the hour', async () => {
    const w = worker(world())
    // Of a whole hour fewer than one in twenty fail: its restarts say that it fails.
    w.cloud.refused['/cour-prod/traffic'] = { status: 503, code: 'DOWN', message: 'x' }
    await open(w)
    expect((host.prop('bars:cour-prod', 'series') as number[]).length).toBe(24)
    expect(read(host, 'stories')).toEqual(['courier fails since', 'shop had a bad hour at'])
  })

  it('opens an environment at the moment chosen', async () => {
    await open()
    await host.select('bars:shop-prod:failed', 80)
    await host.press('then-open')
    const [name, params] = [host.deck[host.deck.length - 1]?.name, host.deck[host.deck.length - 1]?.params]
    expect(name).toBe('env')
    expect(params).toMatchObject({ id: 'shop-prod' })
    expect(Number((params as { at: number }).at)).toBe(at(-1, 15, 15) + 80.5 * 15 * MINUTE)
  })

  it('doesn’t call a day quiet of which nobody counted a visit', async () => {
    const w = worker(world())
    w.cloud.projects = [w.cloud.projects[3]]
    await open(w)
    expect(read(host, 'quiet')).toEqual(['No visits were counted.'])
  })

  it('fits a fold', async () => {
    await open(worker(world()), { env: FOLD })
    expect(tagged(host, 'lane:')).toHaveLength(8)
  })
})
