/** The first page on a phone (C1): the departures, a failure on top, the actions. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { SECOND } from '../src/model/time'
import { at, NOW } from './data'
import { app, type Cron, called, cron, FAILED, read } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function board(world: Cron = cron(), options: Parameters<typeof app>[1] = {}) {
  host = await app(world, options)
  await host.mount('root')
  return host
}
type Row = { key: string; kind: number; title: string; detail: string; at: number | null; timeTone: number }
/** A List's item carries an enum as its number: `warning` of the catalogue's tones. */
const WARNING = 6
const rows = () => host.items('board') as unknown as Row[]
const lines = () => rows().map((r) => (r.kind === 0 ? `# ${r.title}${r.detail ? ` | ${r.detail}` : ''}` : r.title))
const visible = (tag: string) => host.findAll(tag).length > 0
const deck = () => host.deck.map((c) => [c.name, c.params])

describe('the board at 14:26:48', () => {
  it('counts down to the next run and lists what follows', async () => {
    await board()
    expect(host.prop('next-left', 'until')).toBe(at(0, 14, 30))
    expect(host.prop('next-bar', 'from')).toBe(at(0, 14, 15))
    expect(read(host, 'next-open')).toEqual(
      ['Sync inventory', 'Every 15 minutes · inventory::run'].concat('Run Sync inventory now'),
    )
    expect(lines()).toEqual([
      '# LATER TODAY | 37 more runs of Sync inventory',
      'Back up Postgres',
      'Release freeze reminder',
      'billing::run',
      'harness::sweep-pending',
      '# TOMORROW, SAT 19 | 95 more runs of Sync inventory',
      'Sync inventory',
      'Nightly cleanup',
      'Back up Postgres',
      'Back up Postgres',
      'harness::sweep-pending',
      '# LATER',
      'certs::check',
      'Summarise open PRs',
    ])
    const late = rows().find((r) => r.at === at(0, 21))
    expect([late?.detail, late?.timeTone]).toEqual(['Together with Back up Postgres', WARNING])
  })

  it('asks the worker once for the schedules and once for their fires', async () => {
    await board()
    await host.tick(60 * SECOND)
    expect(called(host, 'cron::schedules::list')).toHaveLength(1)
    expect(called(host, 'cron::schedules::fires')).toEqual([
      { from: at(-1), to: at(2), max_per_schedule: 400, viewer_timezone: 'America/Sao_Paulo' },
    ])
  })

  it('goes on by itself when a run passes', async () => {
    await board()
    await host.tick(at(0, 14, 30) - NOW + SECOND)
    expect(host.prop('next-left', 'until')).toBe(at(0, 14, 45))
    await host.tick(at(0, 14, 45) - at(0, 14, 30))
    // Two start at 15:00: the rarest one names it.
    expect(host.prop('next-open', 'title')).toBe('Back up Postgres')
    expect(read(host, 'next-run')).toContain('Together with Sync inventory')
    expect(called(host, 'cron::schedules::list')).toHaveLength(1)
  })

  it('draws what fires every few seconds as its starts per minute', async () => {
    await board()
    const bars = host.find({ type: 'Chart' })
    expect(bars.props?.live).toEqual({ at: at(0, 14, 26), every: 60_000 })
    expect((bars.props?.series as number[]).slice(-2)).toEqual([6, 5])
    await host.tick(20 * SECOND)
    expect((host.find({ type: 'Chart' }).props?.series as number[]).slice(-2)).toEqual([6, 1])
    expect(read(host, 'live:poll')).toEqual(['payments::poll', 'Every 10 seconds · 8,640 a day'])
  })
})

describe('what a tap does', () => {
  it('opens a row, and asks which when it stands for several', async () => {
    await board(cron(), { ui: { actionMenu: () => 1 } })
    await host.itemPress('board', `certs@${at(3, 8)}`)
    expect(deck().at(-1)).toEqual(['schedule', { id: 'certs' }])
    await host.back()
    await host.itemPress('board', rows().find((r) => r.at === at(0, 21))?.key ?? '')
    expect(JSON.stringify(host.menus.at(-1))).toContain('Back up Postgres')
    expect(deck().at(-1)).toEqual(['schedule', { id: 'backup' }])
  })

  it('a long press offers what can be done to it: less for one set in code', async () => {
    const picks = [3, -1]
    await board(cron(), { ui: { actionMenu: () => picks.shift() ?? -1 } })
    const labels = () => (host.menus.at(-1) as { actions: { label: string }[] }).actions.map((a) => a.label)
    await host.itemLongPress('board', `backup@${at(0, 15)}`)
    expect(labels()).toEqual(['Open', 'Run now', 'Pause', 'Edit', 'Delete'])
    expect(deck().at(-1)).toEqual(['new', { id: 'backup' }])
    await host.back()
    await host.itemLongPress('board', `certs@${at(3, 8)}`)
    expect(labels()).toEqual(['Open'])
  })

  it('runs the next one now, and says why it could not', async () => {
    const world = cron()
    await board(world)
    await host.press('next-run-now')
    expect(called(host, 'cron::schedules::run')).toEqual([{ id: 'inventory' }])
    expect(host.toasts.at(-1)?.text).toBe('Sync inventory is running')
    world.broken['cron::schedules::run'] = new HostError('ALREADY_RUNNING', 'a run is in progress')
    await host.press('next-run-now')
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
    expect(host.toasts.at(-1)?.text).toMatch(/^Couldn’t run Sync inventory: /)
  })
})

describe('a failure', () => {
  it('stays on top until it is opened, also after the app is closed', async () => {
    await board()
    expect(read(host, 'failures')[0]).toBe('Sync inventory failed at 11:30')
    await host.press('failure:inventory')
    expect(deck().at(-1)).toEqual(['schedule', { id: 'inventory', run: FAILED }])
    await host.back()
    expect(visible('failures')).toBe(false)
    const storage = Object.fromEntries(host.storage)
    expect(storage).toEqual({ seen: { inventory: at(0, 11, 30) } })
    host.dispose()
    await board(cron(), { storage })
    expect(visible('failures')).toBe(false)
    // Another one is news.
    await host.emitObserved('cron::on-run', {
      schedule_id: 'inventory',
      name: 'Sync inventory',
      run: {
        id: 'b'.repeat(32),
        status: 'failed',
        scheduled_at: at(0, 14, 15),
        started_at: at(0, 14, 15),
        took_ms: 9,
        error: 'no stock',
      },
    })
    expect(read(host, 'failures')).toEqual(['Sync inventory failed at 14:15', 'no stock'])
  })
})

describe('searching', () => {
  it('looks in names, functions and owners, and says when nothing matches', async () => {
    await board()
    await host.press('search')
    await host.type('query', 'back')
    expect(
      new Set(
        rows()
          .filter((r) => r.kind === 1)
          .map((r) => r.title),
      ),
    ).toEqual(new Set(['Back up Postgres']))
    expect(host.prop('next-open', 'title')).toBe('Back up Postgres')
    await host.type('query', 'release')
    expect(host.prop('next-open', 'title')).toBe('Release freeze reminder')
    await host.type('query', 'nothing here')
    expect(read(host, 'empty')[0]).toBe('No schedule matches')
    await host.press('search')
    expect(rows().length).toBeGreaterThan(10)
  })
})

describe('when something is missing', () => {
  it('no schedule at all', async () => {
    await board(cron({ ids: [] }))
    expect(read(host, 'empty')).toContain('Nothing is scheduled')
    await host.press('empty-new')
    expect(deck().at(-1)?.[0]).toBe('new')
  })

  it('a worker that does not answer is asked again', async () => {
    const world = cron({ broken: { 'cron::schedules::list': new HostError('TIMEOUT', 'no answer') } })
    await board(world)
    expect(visible('error')).toBe(true)
    world.broken = {}
    await host.press('retry')
    expect(rows().length).toBeGreaterThan(10)
  })

  it('an answer that fails later keeps what was there, and says so', async () => {
    const world = cron()
    await board(world)
    world.broken['cron::schedules::list'] = new HostError('TIMEOUT', 'no answer')
    await host.emitObserved('cron::on-schedule-changed', { change: 'created', id: 'x' })
    await host.tick(200)
    expect(rows().length).toBeGreaterThan(10)
    expect(host.prop('notice', 'headline')).toBe('This may be out of date')
  })

  it('a store that keeps nothing on disk says it', async () => {
    await board(cron({ durable: false }))
    expect(host.prop('notice', 'headline')).toBe('Saved in memory only')
    host.dispose()
    // Only what workers set in code: nothing of it is lost.
    await board(cron({ durable: false, ids: ['poll', 'certs'] }))
    expect(visible('notice')).toBe(false)
  })

  it('the worker does not know the device’s timezone: the times are UTC, and the page says UTC', async () => {
    await board(cron(), {
      env: { timeZone: 'Mars/Olympus' },
      calls: {
        'cron::schedules::list': (payload) => {
          const { viewer_timezone } = payload as { viewer_timezone: string }
          if (viewer_timezone !== 'UTC') throw new HostError('INVALID_TIMEZONE', `'${viewer_timezone}'`)
          return {
            store: 'ready',
            clock: { timezone: 'UTC', now: NOW, offsets: [{ from: 0, seconds: 0 }] },
            schedules: [],
          }
        },
      },
    })
    expect(read(host)).toContain('0 schedules · UTC')
  })
})

describe('following the worker', () => {
  it('a change is read again, many at once as one', async () => {
    const world = cron({ ids: ['certs'] })
    await board(world)
    world.ids = ['certs', 'cleanup']
    for (let i = 0; i < 5; i++) await host.emitObserved('cron::on-schedule-changed', { change: 'created' })
    await host.tick(200)
    expect(called(host, 'cron::schedules::list')).toHaveLength(2)
    expect(host.prop('next-open', 'title')).toBe('Nightly cleanup')
  })

  it('off screen it follows nothing; back, it reads again', async () => {
    await board()
    expect(host.subscriptions.size).toBe(2)
    await host.env({ visible: false })
    expect(host.subscriptions.size).toBe(0)
    await host.tick(3_600_000)
    expect(called(host, 'cron::schedules::list')).toHaveLength(1)
    await host.env({ visible: true })
    expect(host.prop('next-left', 'until')).toBe(at(0, 15, 30))
    expect(called(host, 'cron::schedules::list')).toHaveLength(2)
  })
})
