/** What happens while an answer is on its way: the answer may be from before it, or after. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { MINUTE, SECOND } from '../src/model/time'
import { at, NOW } from './data'
import { app, type Cron, called, cron, Held, read, runs } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const id = (c: string) => c.padEnd(32, '0')
const failed = {
  id: id('bad'),
  status: 'failed',
  scheduled_at: at(0, 14, 26),
  started_at: at(0, 14, 26),
  took_ms: 9,
  error: 'no reply',
}

describe('a run that ends while an answer is on its way', () => {
  const said = () => read(host, 'beside')[0]
  const wide = (world: Cron, hold: Held) => app(world, { hold, env: { windowClass: 'wide', width: 1200 } })

  it('of the listing, is not undone by it, nor is one that starts', async () => {
    const world = cron({ ids: ['inventory'] })
    const list = new Held('cron::schedules::list')
    host = await wide(world, list)
    await host.mount('root', {})
    await host.tick(250)
    const again = async () => {
      list.hold()
      await host.emitObserved('cron::on-schedule-changed', { id: 'inventory', change: 'updated' } as never)
      await host.tick(200)
    }
    await again()
    await runs(host, world, 'inventory', { ...failed, status: 'running', took_ms: undefined, error: undefined })
    expect(said()).toBe('Made by hand · Running')
    // The answer is from before it started.
    await list.letGo(host)
    expect(said()).toBe('Made by hand · Running')
    world.over.inventory = { ...world.over.inventory, running: 1, running_ids: [failed.id] }
    await again()
    await runs(host, world, 'inventory', failed)
    // The answer is from before it ended.
    await list.letGo(host)
    expect(said()).toBe('Made by hand · Active')
  })

  it('of the times of a window, keeps its mark, also in a view that opens later', async () => {
    const world = cron({ ids: ['inventory'], marks: {} })
    const fires = new Held('cron::schedules::fires')
    host = await wide(world, fires)
    fires.hold()
    const page = await host.mount('root', {})
    await host.tick(250)
    await runs(host, world, 'inventory', failed)
    await fires.letGo(host)
    const marks = () =>
      (host.prop('tracks', 'tracks') as { marks: { at: number; state?: string }[] }[])[0].marks.filter(
        (m) => m.at === failed.scheduled_at,
      )
    expect(marks()).toMatchObject([{ state: 'failed' }])
    await host.mount('root', {})
    await host.unmount(page)
    expect(called(host, 'cron::schedules::fires')).toHaveLength(1)
    expect(marks()).toMatchObject([{ state: 'failed' }])
  })

  it('asked for by hand, frees its button though its answer comes later', async () => {
    const world = cron()
    const run = new Held('cron::schedules::run')
    host = await app(world, { hold: run })
    await host.mount('schedule', { id: 'inventory' })
    await host.tick(250)
    run.hold()
    const pressed = host.press('run')
    await host.emitObserved('cron::on-run', {
      schedule_id: 'inventory',
      run: { id: id('new'), status: 'ok', started_at: host.clock, took_ms: 5 },
    } as never)
    await run.letGo(host)
    await pressed
    await host.press('run')
    expect(called(host, 'cron::schedules::run')).toHaveLength(2)
  })
})

describe('one that fires every few seconds', () => {
  it('counts its hours again while it runs well, now and then', async () => {
    const hour = { from: at(0, 14), ok: 100, failed: 0, skipped: 0, took_ms: 500 }
    const dense = { expression: '*/10 * * * * *', per_day: 8640, description: { kind: 'custom' } }
    const world = cron({
      ids: ['inventory'],
      over: { inventory: dense },
      runs: { inventory: { totals: {}, runs: [], hours: [hour] } },
    })
    host = await app(world)
    await host.mount('schedule', { id: 'inventory' })
    await host.tick(250)
    expect(host.prop('hours', 'series')).toEqual([100])
    hour.ok = 103
    for (let i = 0; i < 3; i++) {
      const when = NOW + i * 10 * SECOND
      const run = { id: id(`p${i}`), status: 'ok', scheduled_at: when, started_at: when, took_ms: 5 }
      await host.emitObserved('cron::on-run', { schedule_id: 'inventory', run } as never)
    }
    expect(called(host, 'cron::runs::list')).toHaveLength(1)
    await host.tick(12 * SECOND)
    expect(host.prop('hours', 'series')).toEqual([103])
    expect(called(host, 'cron::runs::list')).toHaveLength(2)
  })
  it('does not keep the hour from passing', async () => {
    const hour = (h: number, ok: number) => ({ from: at(0, h), ok, failed: 0, skipped: 0, took_ms: 500 })
    const dense = { expression: '*/10 * * * * *', per_day: 8640, description: { kind: 'custom' } }
    const world = cron({
      ids: ['inventory'],
      over: { inventory: dense },
      runs: { inventory: { totals: {}, runs: [], hours: [hour(14, 100)] } },
    })
    host = await app(world)
    await host.mount('schedule', { id: 'inventory' })
    await host.tick(250)
    for (let i = 1; i <= 100; i++) {
      await host.tick(MINUTE)
      const when = NOW + i * MINUTE
      const run = { id: id(`h${i}`), status: 'ok', scheduled_at: when, started_at: when, took_ms: 5 }
      await host.emitObserved('cron::on-run', { schedule_id: 'inventory', run } as never)
    }
    // 14:26 was an hour and forty minutes ago: this is the third hour.
    expect(host.prop('hours', 'series')).toHaveLength(3)
  })
})

describe('a device whose clock is ahead of the worker’s', () => {
  const reads = () => called(host, 'cron::schedules::list').length

  it('asks again soon for the run after the one that came, and not all the time', async () => {
    const world = cron({ ids: ['cleanup'], over: { cleanup: { next_at: NOW + MINUTE } } })
    host = await app(world)
    await host.mount('schedule', { id: 'cleanup' })
    await host.tick(250)
    const canSkip = () => host.prop('skip-next', 'visible') !== false
    expect(canSkip()).toBe(true)
    // The time came here, and not there yet.
    await host.tick(MINUTE + 5 * SECOND)
    expect(canSkip()).toBe(false)
    const before = reads()
    world.over.cleanup = { next_at: at(1, 3) }
    await host.tick(10 * SECOND)
    expect(reads()).toBe(before + 1)
    expect(canSkip()).toBe(true)
    // It is known: nothing is left to ask.
    await host.tick(10 * MINUTE)
    expect(reads()).toBe(before + 1)
  })

  it('by ten minutes, asks a few times', async () => {
    const world = cron({ ids: ['cleanup'], over: { cleanup: { next_at: NOW + MINUTE } } })
    host = await app(world)
    await host.mount('root')
    await host.tick(250)
    const before = reads()
    await host.tick(11 * MINUTE)
    expect(reads() - before).toBeGreaterThan(4)
    expect(reads() - before).toBeLessThan(12)
  })
})
