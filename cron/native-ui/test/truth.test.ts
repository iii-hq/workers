/** What the pages and the widgets say is so: nothing they show is more than the worker knows. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { DAY, MINUTE } from '../src/model/time'
import { at, NOW } from './data'
import { app, called, cron, read, runs } from './fake'

let host: TestHost
afterEach(() => host?.dispose())
const L = { size: 'L', w: 352, h: 300 } as const
const S = { size: 'S', w: 170, h: 118 } as const
const M = { size: 'M', w: 352, h: 118 } as const
const failed = (id: string, when: number) => ({
  id: id.padEnd(32, '0'),
  status: 'failed',
  scheduled_at: when,
  started_at: when,
  took_ms: 100,
  error: 'no reply',
})

describe('an agent’s chat', () => {
  it('that the schedule made for itself is never sent back as one somebody chose', async () => {
    host = await app(cron())
    await host.mount('new', { id: 'digest' })
    await host.tick(250)
    await host.type('prompt', 'Summarise open and stale PRs')
    await host.press('save')
    const [sent] = called(host, 'cron::schedules::update')
    // It had no profile nor model, which a chat of its own needs: the first offered.
    expect(sent.target).toEqual({ agent: { prompt: 'Summarise open and stale PRs', profile: 'ops' } })
  })

  it('keeps the folder it works in when something else changes', async () => {
    host = await app(cron({ over: { digest: { target: { agent: { model: 'acme::m', folder: '/work/shop' } } } } }))
    await host.mount('new', { id: 'digest' })
    await host.tick(250)
    await host.type('prompt', 'Summarise open and stale PRs')
    await host.press('save')
    const [sent] = called(host, 'cron::schedules::update')
    expect(sent.target).toEqual({
      agent: { prompt: 'Summarise open and stale PRs', folder: '/work/shop', model: 'acme::m' },
    })
  })
})

describe('without the state worker', () => {
  it('the saved ones are said to be stopped, and none has a next run', async () => {
    host = await app(
      cron({
        ids: ['cleanup', 'inventory'],
        store: 'none',
        over: { cleanup: { next_at: undefined }, inventory: { next_at: undefined } },
      }),
    )
    await host.mount('root', {})
    await host.tick(250)
    expect(read(host, 'notice')).toEqual([
      'Saved schedules are stopped',
      'This engine has no state worker, where they are kept: they run again when it is back.',
    ])
    expect(host.findAll('next-run')).toHaveLength(0)
  })
})

describe('one that is not in the listing', () => {
  it('is gone only once the saved ones are read', async () => {
    host = await app(cron({ ids: ['poll'], store: 'starting' }))
    await host.mount('schedule', { id: 'inventory' })
    await host.tick(300)
    expect(read(host).join(' | ')).not.toContain('gone')
    expect(read(host).join(' | ')).toContain('The saved schedules are not here yet')
    for (const [widget, cell] of [
      ['next', S],
      ['last', M],
    ] as const) {
      host.dispose()
      host = await app(cron({ ids: ['poll'], store: 'starting' }))
      await host.mountWidget(widget, { schedule: 'inventory' }, cell)
      expect(read(host, 'widget-empty')).toEqual(['The saved schedules are not here yet'])
    }
  })
})

describe('a failure', () => {
  // It failed 25 hours ago, and passed since.
  const world = () =>
    cron({
      ids: ['cleanup'],
      marks: { cleanup: [{ id: 'f'.padEnd(32, '0'), at: at(-1, 3), status: 'failed' }] },
      over: {
        cleanup: {
          last: { id: 'g'.padEnd(32, '0'), status: 'ok', scheduled_at: at(0, 3), started_at: at(0, 3), took_ms: 100 },
          last_failed: failed('f', at(-1, 3)),
        },
      },
    })

  it('stays until it is opened, a day later and after a run that passed', async () => {
    host = await app(world(), { now: at(0, 3, 1) })
    await host.mountWidget('soon', {}, L)
    expect(host.findAll('soon-failed')).toHaveLength(1)
    host.dispose()
    host = await app(world(), { now: NOW + DAY })
    await host.mount('root', {})
    await host.tick(250)
    expect(read(host, 'failures')).toEqual(['Nightly cleanup failed at 17 Dec at 03:00', 'no reply'])
  })
})

describe('the end of a schedule', () => {
  it('is when it expires, or after so many runs, counted as the worker counts them', async () => {
    host = await app(
      cron({
        ids: ['cleanup'],
        over: { cleanup: { max_fires: 3, fired: 1, fires: 5, ends_at: at(2, 3), expires_at: at(2, 3) } },
      }),
    )
    await host.mount('schedule', { id: 'cleanup' })
    await host.tick(250)
    expect(read(host, 'ends')).toEqual(['Ends', 'Sun 03:00, or after 3 runs: 2 left'])
    expect(read(host, 'next').length).toBeGreaterThan(1)
    host.dispose()
    host = await app(
      cron({ ids: ['cleanup'], over: { cleanup: { max_fires: 3, fired: 3, fires: 3, next_at: undefined } } }),
    )
    await host.mount('schedule', { id: 'cleanup' })
    await host.tick(250)
    expect(read(host, 'ends')).toEqual(['Ended', 'After 3 runs'])
    expect(read(host, 'next')).toEqual(['NEXT', 'Nothing left to run.'])
  })

  it('a run by hand does not count', async () => {
    host = await app(cron({ ids: ['cleanup'], over: { cleanup: { max_fires: 1, fired: 0, fires: 1 } } }))
    await host.mount('schedule', { id: 'cleanup' })
    await host.tick(250)
    expect(read(host, 'next')).not.toContain('Nothing left to run.')
    void MINUTE
  })
})

describe('run now', () => {
  const ended = (host: TestHost, id: string) =>
    host.emitObserved('cron::on-run', {
      schedule_id: id,
      run: { id: 'new'.padEnd(32, '0'), status: 'ok', started_at: host.clock, took_ms: 5 },
    } as never)

  it('starts one run for a double tap, until that run ends', async () => {
    host = await app(cron())
    await host.mount('root', {})
    await host.tick(300)
    await Promise.all([host.press('next-run-now'), host.press('next-run-now')])
    expect(called(host, 'cron::schedules::run')).toHaveLength(1)
    await host.press('next-run-now')
    expect(called(host, 'cron::schedules::run')).toHaveLength(1)
    expect(host.prop('next-run-now', 'loading')).toBe(true)
    await ended(host, 'inventory')
    await host.tick(50)
    await host.press('next-run-now')
    expect(called(host, 'cron::schedules::run')).toHaveLength(2)
  })

  it('on a schedule’s page and in the widget too', async () => {
    host = await app(cron())
    await host.mount('schedule', { id: 'inventory' })
    await host.tick(250)
    await host.press('run')
    await host.press('run')
    expect(called(host, 'cron::schedules::run')).toHaveLength(1)
    host.dispose()
    const ran = {
      id: 'r'.padEnd(32, '0'),
      status: 'ok',
      scheduled_at: at(0, 14, 15),
      started_at: at(0, 14, 15),
      took_ms: 9,
    }
    host = await app(cron({ over: { inventory: { last: ran } } }))
    await host.mountWidget('last', { schedule: 'inventory' }, L)
    await host.tick(250)
    await host.press('last-run')
    await host.press('last-run')
    expect(called(host, 'cron::schedules::run')).toHaveLength(1)
  })

  it('may be pressed again when the run could not start', async () => {
    const world = cron()
    host = await app(world)
    await host.mount('schedule', { id: 'inventory' })
    await host.tick(250)
    const { HostError } = await import('@iii-dev/native-ui/testing')
    world.broken['cron::schedules::run'] = new HostError('ALREADY_RUNNING', 'a run is in progress')
    await host.press('run')
    world.broken = {}
    await host.press('run')
    expect(called(host, 'cron::schedules::run')).toHaveLength(2)
  })
})

describe('a save whose answer was lost', () => {
  it('saved again makes one schedule, and a change meanwhile changes that one', async () => {
    // The worker made it; the answer did not come back.
    const world = cron({ ids: [], lost: new Set(['cron::schedules::create']) })
    host = await app(world)
    await host.mount('new', { line: 'weekdays at 9, billing::run' })
    await host.tick(250)
    await host.press('save')
    expect(host.toasts.at(-1)?.text).toBe(
      'The engine did not say whether it was saved. Saving again does not make a second one',
    )
    expect(host.prop('save', 'enabled')).toBe(true)
    await host.type('name', 'Bill the customers')
    await host.tick(250)
    await host.press('save')
    const [first, second] = called(host, 'cron::schedules::create')
    expect(first.id).toMatch(/^[0-9a-f]{32}$/)
    expect(second.id).toBe(first.id)
    const [changed] = called(host, 'cron::schedules::update')
    expect(changed).toMatchObject({ id: first.id, name: 'Bill the customers', expression: '0 0 9 * * Mon-Fri' })
    expect(changed.revision).toBeUndefined()
    // One schedule, with the name it was given last.
    expect(world.ids).toEqual([first.id])
    expect(world.over[String(first.id)]).toMatchObject({ name: 'Bill the customers', target: first.target })
  })
})

describe('times that are not changed', () => {
  it('a one-off that ran is renamed: nothing in its times is checked again', async () => {
    const { HostError } = await import('@iii-dev/native-ui/testing')
    const world = cron({
      ids: ['cleanup'],
      over: { cleanup: { expression: '0 0 9 18 12 * 2026', description: { kind: 'once', at: at(0, 9) } } },
      broken: {
        'cron::schedules::preview': new HostError('NO_FUTURE_FIRE', 'this expression has no fire after now'),
      },
    })
    host = await app(world)
    await host.mount('new', { id: 'cleanup' })
    await host.tick(250)
    await host.type('name', 'Reminder')
    await host.tick(250)
    expect(host.findAll('refused')).toHaveLength(0)
    expect(host.prop('save', 'enabled') ?? true).toBe(true)
    await host.press('save')
    const [sent] = called(host, 'cron::schedules::update')
    expect(sent.name).toBe('Reminder')
    expect(sent.expression).toBeUndefined()
  })

  it('a time that has passed, asked for, is refused in words', async () => {
    const { HostError } = await import('@iii-dev/native-ui/testing')
    const world = cron({
      broken: {
        'cron::schedules::preview': new HostError('NO_FUTURE_FIRE', 'this expression has no fire after now'),
      },
    })
    host = await app(world)
    await host.mount('new', { line: 'today at 9, billing::run' })
    await host.tick(250)
    expect(read(host, 'refused')).toEqual(['It would never run again: this time has passed'])
    expect(host.prop('save', 'enabled')).toBe(false)
  })
})

describe('a fire that started nothing', () => {
  it('leaves the last run as it was, before a reload and after', async () => {
    const ran = {
      id: 'f'.padEnd(32, '0'),
      status: 'failed',
      scheduled_at: at(0, 14, 15),
      started_at: at(0, 14, 15),
      took_ms: 1000,
      error: 'no reply',
    }
    const world = cron({ ids: ['inventory'], over: { inventory: { last: ran, last_failed: ran } } })
    host = await app(world)
    await host.mountWidget('last', { schedule: 'inventory' }, L)
    await host.tick(250)
    const before = read(host, 'last-headline')
    await runs(host, world, 'inventory', { id: 'x'.padEnd(32, '0'), status: 'skipped', scheduled_at: at(0, 14, 30) })
    await host.tick(50)
    expect(read(host, 'last-headline')).toEqual(before)
    host.dispose()
    host = await app(world)
    await host.mountWidget('last', { schedule: 'inventory' }, L)
    await host.tick(250)
    expect(read(host, 'last-headline')).toEqual(before)
  })
})
