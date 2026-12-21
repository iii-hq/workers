/** The first page on a phone (C1): the departures, a failure on top, the actions. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { SECOND } from '../src/model/time'
import { at, NOW } from './data'
import { app, type Cron, called, cron, FAILED, read, runs } from './fake'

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
    expect(read(host, 'next-open')).toEqual(['Sync inventory', 'Every 15 minutes · inventory::run', 'Skip'])
    expect(host.prop('next-left', 'size')).toBe(72)
    expect(host.prop('next-name', 'role')).toBe('heading')
    expect(host.prop('next-skip', 'small')).toBeFalsy()
    expect(host.find('next-run-now')).toMatchObject({ type: 'Button', props: { kind: 'primary', icon: 'circle-play' } })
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
    expect(host.prop('next-name', 'text')).toBe('Back up Postgres')
    expect(read(host, 'next-run')).toContain('Together with Sync inventory')
    expect(called(host, 'cron::schedules::list')).toHaveLength(1)
  })

  it('draws what fires every few seconds as its starts per minute', async () => {
    await board()
    const bars = host.find({ type: 'Chart' })
    expect(bars.props?.live).toEqual({ at: at(0, 14, 26), every: 60_000 })
    expect((bars.props?.series as number[] | undefined)?.slice(-2)).toEqual([6, 5])
    await host.tick(20 * SECOND)
    expect((host.find({ type: 'Chart' }).props?.series as number[] | undefined)?.slice(-2)).toEqual([6, 1])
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
    const picks = [4, -1]
    await board(cron(), { ui: { actionMenu: () => picks.shift() ?? -1 } })
    const labels = () => (host.menus.at(-1) as { actions: { label: string }[] }).actions.map((a) => a.label)
    await host.itemLongPress('board', `backup@${at(0, 15)}`)
    expect(labels()).toEqual(['Open', 'Run now', 'Skip 15:00', 'Pause', 'Edit', 'Delete'])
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
    const run = { id: 'new'.padEnd(32, '0'), status: 'ok', started_at: host.clock, took_ms: 5 }
    await host.emitObserved('cron::on-run', { schedule_id: 'inventory', run } as never)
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
    await host.press('failures')
    expect(deck().at(-1)).toEqual(['schedule', { id: 'inventory', run: FAILED }])
    await host.back()
    expect(visible('failures')).toBe(false)
    const storage = Object.fromEntries(host.storage)
    expect(storage.seen).toEqual({ inventory: at(0, 11, 30) })
    host.dispose()
    const world = cron()
    await board(world, { storage })
    expect(visible('failures')).toBe(false)
    // Another one is news.
    const failed = { status: 'failed', scheduled_at: at(0, 14, 15), started_at: at(0, 14, 15), took_ms: 9 }
    await runs(host, world, 'inventory', { ...failed, id: 'b'.repeat(32), error: 'no stock' })
    expect(read(host, 'failures')).toEqual(['Sync inventory failed at 14:15'])
    await host.tick(SECOND)
    expect(read(host, 'failures')).toEqual(['Sync inventory failed at 14:15', 'no stock'])
  })
})

describe('failures of several', () => {
  it('are one line that names them, and asks which to open', async () => {
    const picks = [1]
    const world = cron()
    await board(world, { ui: { actionMenu: () => picks.shift() ?? -1 } })
    const failed = (id: string, n: number) =>
      runs(host, world, id, { id: `${id}${n}`.padEnd(32, '0'), status: 'failed', started_at: host.clock, took_ms: 9 })
    await failed('backup', 1)
    expect(read(host, 'failures')).toEqual(['Back up Postgres and Sync inventory failed'])
    await failed('cleanup', 1)
    expect(read(host, 'failures')).toEqual(['Back up Postgres, Nightly cleanup and 1 more failed'])
    expect(host.findAll({ type: 'Card' }).filter((c) => c.props?.tone === 'danger')).toHaveLength(1)
    await host.press('failures')
    const labels = (host.menus.at(-1) as { actions: { label: string }[] }).actions.map((a) => a.label)
    expect(labels).toEqual([
      'Back up Postgres failed at 14:26:48',
      'Nightly cleanup failed at 14:26:48',
      'Sync inventory failed at 11:30',
    ])
    expect(deck().at(-1)).toEqual(['schedule', { id: 'cleanup', run: 'cleanup1'.padEnd(32, '0') }])
  })

  it('a minute of them among the live bars is red; the others are muted, and the minute now is the ink', async () => {
    const world = cron()
    await board(world)
    await runs(host, world, 'poll', {
      id: 'p'.repeat(32),
      status: 'failed',
      scheduled_at: at(0, 14, 25, 30),
      started_at: at(0, 14, 25, 30),
      took_ms: 9,
    })
    const tones = host.prop('live-bars:poll', 'tones') as (string | null)[]
    expect(tones.at(-1)).toBeNull()
    expect(tones.at(-2)).toBe('danger')
    expect(new Set(tones.slice(0, -2))).toEqual(new Set(['muted']))
  })
})

describe('why a run failed', () => {
  const fail = (world: Cron, id: string, n: number) =>
    runs(host, world, id, {
      id: `${id}${n}x`.padEnd(32, '0'),
      status: 'failed',
      started_at: host.clock + n / 100,
      took_ms: 9,
      error: `reason ${n} of ${id}`,
    })
  const lists = () => called(host, 'cron::schedules::list').length

  it('is read once for a burst of them', async () => {
    const world = cron({ marks: {} })
    await board(world)
    for (let n = 0; n < 20; n++) await fail(world, 'backup', n)
    expect(lists()).toBe(1)
    await host.tick(SECOND)
    expect(lists()).toBe(2)
    expect(read(host, 'failures')).toContain('reason 19 of backup')
    expect(called(host, 'cron::schedules::fires')).toHaveLength(1)
    await host.tick(60 * SECOND)
    expect(lists()).toBe(2)
  })

  it('each one counts as it comes, before the clock on screen moves', async () => {
    const world = cron({ marks: {} })
    await board(world)
    for (const n of [1, 2, 3]) {
      await host.tick(SECOND)
      await fail(world, 'backup', n)
      const [first] = read(host, 'failures')
      expect(first).toBe(`Back up Postgres failed ${n > 1 ? `${n} times, last ` : ''}at 14:26:${48 + n}`)
    }
  })

  it('is read every ten seconds at most for one that fails all the time', async () => {
    const world = cron({ marks: {}, over: { backup: { per_day: 86_400 } } })
    await board(world)
    for (let n = 0; n < 35; n++) {
      await fail(world, 'backup', n)
      await host.tick(SECOND)
      if (n > 1)
        expect(
          read(host, 'failures').some((text) => text.startsWith('reason')),
          String(n),
        ).toBe(true)
    }
    expect(lists()).toBe(5)
  })

  it('is not read under another page, and is when that one closes', async () => {
    const world = cron({ marks: {} })
    await board(world)
    await host.press('next-name')
    const asked = called(host, 'cron::runs::list').length
    await fail(world, 'backup', 1)
    await host.tick(10 * SECOND)
    expect([lists(), called(host, 'cron::runs::list').length]).toEqual([1, asked])
    await host.back()
    await host.tick(SECOND)
    expect(lists()).toBe(2)
    expect(read(host, 'failures')).toContain('reason 1 of backup')
  })

  it('one that cannot be read is a failure all the same', async () => {
    const world = cron({ marks: {} })
    await board(world)
    world.broken['cron::schedules::list'] = new HostError('TIMEOUT', 'no answer')
    await fail(world, 'backup', 1)
    await host.tick(SECOND)
    expect(lists()).toBe(2)
    expect(read(host, 'failures')).toContain('Back up Postgres failed at 14:26:48')
    expect(read(host, 'failures')).not.toContain('reason 1 of backup')
    world.broken = {}
    await host.tick(10 * SECOND)
    expect(lists()).toBe(3)
    expect(read(host, 'failures')).toContain('reason 1 of backup')
  })
})

describe('a record that is no schedule', () => {
  it('is shown as it is, and can only be deleted', async () => {
    const said = 'unknown field `colour`, expected one of `id`, `name`, `revision`, `expression`'
    const broken = { broken: said, enabled: false, next_at: undefined, revision: undefined }
    const world = cron({ over: { cleanup: { ...broken, target: undefined, per_day: 0, expression: '' } } })
    const picks = [1]
    await board(world, { ui: { actionMenu: () => picks.shift() ?? -1, confirm: () => true } })
    const row = rows().find((r) => r.title === 'Nightly cleanup')
    expect(row?.detail).toBe('Can’t run: its record has a field this cron worker does not know')
    await host.itemPress('board', row?.key ?? '')
    expect(read(host, 'broken')).toEqual([
      'This schedule can’t run',
      'Its record has a field this cron worker does not know, “colour”: a newer version of the cron worker may have written it.',
      'It stays as it is until it is deleted.',
      'What the worker said',
    ])
    await host.press('broken-raw')
    expect(read(host, 'broken-said')).toEqual([said])
    for (const tag of ['run', 'pause', 'words', 'history']) expect(visible(tag)).toBe(false)
    await host.press('schedule-menu')
    expect((host.menus.at(-1) as { actions: { label: string }[] }).actions.map((a) => a.label)).toEqual([
      'Copy its id',
      'Delete',
    ])
    expect(world.ids).not.toContain('cleanup')
    expect(host.deck).toHaveLength(1)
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
    expect(host.prop('next-name', 'text')).toBe('Back up Postgres')
    await host.type('query', 'release')
    expect(host.prop('next-name', 'text')).toBe('Release freeze reminder')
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
    expect(host.prop('next-name', 'text')).toBe('Nightly cleanup')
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
