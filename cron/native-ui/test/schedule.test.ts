/** One schedule (C4), as a page and as the column beside the tracks (C6). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { MINUTE, SECOND } from '../src/model/time'
import { at, NOW } from './data'
import { app, type Cron, called, cron, FAILED, Held, INVENTORY_RUNS, read, runs } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
type Options = Parameters<typeof app>[1]
async function schedule(params: object, world: Cron = cron(), options: Options = {}) {
  host = await app(world, options)
  await host.mount('schedule', params as never)
}
const visible = (tag: string) => host.findAll(tag).length > 0
const pick = (...choices: number[]) => ({ ui: { actionMenu: () => choices.shift() ?? -1, confirm: () => true } })

describe('a saved schedule', () => {
  it('its times in words, its runs as bars, and the one that failed under them', async () => {
    await schedule({ id: 'inventory' })
    expect(read(host, 'words')).toEqual(['Every 15 minutes, all day'])
    expect(host.prop('bars', 'series')).toHaveLength(48)
    // The host puts the space before a unit.
    expect(host.prop('bars', 'unit')).toBe('s')
    expect(host.prop('bars', 'selected')).toBe(36)
    expect(read(host, 'history').slice(0, 2)).toEqual(['LAST 48 RUNS', '47 of 48 passed'])
    expect(read(host, 'run-card')).toEqual([
      'Failed',
      '30 s',
      'warehouse-api sent no reply.',
      'Run again',
      'Copy trace id',
    ])
    expect(read(host, 'what')).toContain('{\n  "full": true\n}')
  })

  it('at a narrow width the state goes on its own line under the time, so no word of it breaks', async () => {
    await schedule({ id: 'inventory' }, cron(), { env: { width: 320 } })
    expect(read(host, 'run-head')).not.toContain('Failed')
    expect(read(host, 'run-line')).toEqual(['Failed', '30 s'])
    host.dispose()
    await schedule({ id: 'inventory' }, cron(), { env: { width: 420 } })
    expect(read(host, 'run-head')).toEqual(expect.arrayContaining(['Failed', '30 s']))
    expect(host.findAll('run-line')).toHaveLength(0)
    host.dispose()
    // A host that doesn't say its width: one line, as before.
    await schedule({ id: 'inventory' }, cron(), { env: { width: 0 } })
    expect(host.findAll('run-line')).toHaveLength(0)
  })

  it('a tap on a bar shows that run; its trace id can be copied', async () => {
    await schedule({ id: 'inventory' })
    await host.select('bars', 47)
    expect(read(host, 'run-card')).toEqual([
      'Passed',
      '1.2 s',
      'Started 60 ms after its time. Usually takes 1.2 s.',
      'Copy trace id',
    ])
    await host.press('copy-trace')
    expect(host.clipboard).toEqual(['run0'.padEnd(32, '0')])
  })

  it('opened at a run, shows that one', async () => {
    const first = (INVENTORY_RUNS.runs as { id: string }[])[47].id
    await schedule({ id: 'inventory', run: first })
    expect(host.prop('bars', 'selected')).toBe(0)
    await schedule({ id: 'inventory', run: FAILED })
    expect(host.prop('bars', 'selected')).toBe(36)
  })

  it('a run started now is seen running, then as the last bar', async () => {
    const world = cron()
    await schedule({ id: 'inventory' }, world)
    await host.press('run')
    const run = { id: 'n'.repeat(32), status: 'running', started_at: NOW }
    const tell = (r: Record<string, unknown>) => runs(host, world, 'inventory', r)
    await tell(run)
    expect(visible('running')).toBe(true)
    expect(host.find('schedule').props?.subtitle).toBe('Running · Made by hand')
    await tell({ ...run, status: 'ok', took_ms: 900 })
    expect(visible('running')).toBe(false)
    // The events said it all: nothing was read again.
    await host.tick(10 * SECOND)
    for (const fn of ['cron::runs::list', 'cron::schedules::get', 'cron::schedules::list']) {
      expect(called(host, fn), fn).toHaveLength(1)
    }
    expect(read(host, 'history')[1]).toBe('47 of 48 passed')
    await host.select('bars', 47)
    expect(read(host, 'run-card').slice(0, 3)).toEqual(['Passed', '0.9 s', 'Asked for by hand. Usually takes 1.2 s.'])
  })

  it('reads a failed check after a successful run event without reloading the page', async () => {
    const target = { agent: { model: 'm', only_if: { function_id: 'acme::pending' } } }
    const world = cron({ over: { digest: { target } } })
    await schedule({ id: 'digest' }, world)
    const run = { id: 'c'.repeat(32), scheduled_at: NOW, started_at: NOW }
    await runs(host, world, 'digest', { ...run, status: 'running' })
    await host.tick(SECOND)
    expect(called(host, 'cron::runs::list')).toHaveLength(1)
    await runs(host, world, 'digest', { ...run, status: 'ok', took_ms: 900, check: 'Timed out' })
    expect(read(host, 'run-note').join('')).not.toContain('Check failed')
    await host.tick(SECOND)
    expect(called(host, 'cron::runs::list')).toHaveLength(2)
    expect(read(host, 'run-note').join('')).toContain('Check failed (Timed out)')
    expect(called(host, 'cron::schedules::list')).toHaveLength(1)
  })

  it('why one failed is read after its event, once for a burst, and only for the schedule on screen', async () => {
    const world = cron()
    await schedule({ id: 'inventory' }, world)
    const fail = (id: string, n: number) =>
      runs(host, world, id, {
        id: `x${n}`.padEnd(32, '0'),
        status: 'failed',
        started_at: NOW + n,
        took_ms: 5,
        error: `reason ${n}`,
      })
    for (let n = 0; n < 10; n++) await fail('backup', n)
    await host.tick(5 * SECOND)
    expect(called(host, 'cron::runs::list')).toHaveLength(1)
    for (let n = 0; n < 10; n++) await fail('inventory', n)
    await host.select('bars', 47)
    expect(read(host, 'run-card').slice(0, 3)).toEqual(['Failed', 'under 0.1 s', 'Reading why…'])
    await host.tick(SECOND)
    expect(read(host, 'run-card').slice(0, 3)).toEqual(['Failed', 'under 0.1 s', 'reason 9.'])
    expect(called(host, 'cron::runs::list')).toEqual([
      { id: 'inventory', limit: 60 },
      { id: 'inventory', limit: 60 },
    ])
    expect(called(host, 'cron::schedules::list')).toHaveLength(1)
  })

  it('the next three, with what starts then', async () => {
    const world = cron({ clashes: () => [{ id: 'backup', name: 'Back up Postgres', at: at(0, 15) }] })
    await schedule({ id: 'inventory' }, world)
    const times = host.findAll({ type: 'Timestamp' }, { within: host.find('next').id }).map((n) => n.props?.at)
    expect(times).toEqual([at(0, 14, 30), at(0, 14, 45), at(0, 15)])
    expect(read(host, 'next')).toEqual(['NEXT', 'with Back up Postgres', 'Skip the next run'])
    await host.tick(at(0, 14, 30) - NOW + SECOND)
    expect(called(host, 'cron::schedules::preview')).toHaveLength(2)
    const after = host.findAll({ type: 'Timestamp' }, { within: host.find('next').id }).map((n) => n.props?.at)
    expect(after).toEqual([at(0, 14, 45), at(0, 15), at(0, 15, 15)])
  })

  it('stops at its limits: no fire is promised past them', async () => {
    const world = cron({ over: { inventory: { max_fires: 49, ends_at: at(0, 18), expires_at: at(0, 18) } } })
    await schedule({ id: 'inventory' }, world)
    expect(host.findAll({ type: 'Timestamp' }, { within: host.find('next').id })).toHaveLength(1)
    expect(read(host, 'ends')).toEqual(['Ends', 'Today at 18:00, or after 49 runs: 1 left'])
  })

  it('pauses and resumes', async () => {
    await schedule({ id: 'inventory' })
    await host.press('pause')
    await host.emitObserved('cron::on-schedule-changed', { change: 'paused', id: 'inventory' })
    await host.tick(200)
    expect(host.find('schedule').props?.subtitle).toBe('Paused · Made by hand')
    expect(read(host, 'next')).toEqual(['NEXT', 'Paused: nothing runs.'])
    await host.press('resume')
    await host.emitObserved('cron::on-schedule-changed', { change: 'resumed', id: 'inventory' })
    await host.tick(200)
    expect(host.find('schedule').props?.subtitle).toBe('Active · Made by hand')
  })

  it('is deleted only when the person is sure', async () => {
    const world = cron()
    let sure = false
    host = await app(world, { ui: { actionMenu: () => 2, confirm: () => sure } })
    await host.mount('root')
    await host.itemPress('board', `backup@${at(0, 15)}`)
    await host.press('schedule-menu')
    expect(world.ids).toContain('backup')
    sure = true
    await host.press('schedule-menu')
    expect(world.ids).not.toContain('backup')
    expect(host.deck.map((c) => c.name)).toEqual(['root'])
  })

  it('without a store nothing can be changed', async () => {
    await schedule({ id: 'inventory' }, cron({ store: 'starting' }), pick(-1))
    for (const button of ['pause', 'run']) expect(host.prop(button, 'enabled')).toBe(false)
    await host.press('schedule-menu')
    expect((host.menus[0] as { actions: object[] }).actions).toHaveLength(1)
  })

  it('that never ran says so, and a reading that fails says why', async () => {
    const world = cron({ runs: {} })
    await schedule({ id: 'cleanup' }, world)
    expect(read(host, 'history')).toEqual(['LAST RUNS', 'It has not run yet.'])
    host.dispose()
    world.broken['cron::runs::list'] = new HostError('STORE_UNAVAILABLE', 'the state worker did not answer')
    await schedule({ id: 'cleanup' }, world)
    expect(read(host, 'runs-error')[0]).toMatch(/^Couldn’t read its runs: /)
  })
})

describe('an agent’s', () => {
  it('shows what the agent is told', async () => {
    await schedule({ id: 'digest' })
    expect(read(host, 'words')).toEqual(['Weekdays at 09:00'])
    expect(read(host, 'does')).toEqual(['Runs', 'an agent'])
    expect(read(host, 'prompt')).toEqual(['Tells it', 'Summarise open PRs'])
  })

  it('made by an agent: whose it is, and that the harness checks it', async () => {
    const world = cron({ over: { backup: { owner: { kind: 'agent' }, authority: { via: 'harness' } } } })
    world.runs.backup = {
      runs: [
        {
          id: 'x'.repeat(32),
          status: 'blocked',
          scheduled_at: at(0, 9),
          started_at: at(0, 9),
          error: 'backup::run needs a person’s approval',
        },
      ],
    }
    await schedule({ id: 'backup' }, world)
    expect(host.find('schedule').props?.subtitle).toBe('Active · Made by an agent')
    expect(visible('checked')).toBe(true)
    expect(read(host, 'run-note')).toEqual([
      'The agent that made this schedule may not make this call any more: backup::run needs a person’s approval. Nothing was called.',
    ])
  })
})

describe('its runs as bars', () => {
  const few = (n: number) => ({
    runs: { inventory: { runs: (INVENTORY_RUNS.runs as object[]).slice(0, n) } },
  })

  it('as many slots for one run as for many, the title saying how many ran', async () => {
    await schedule({ id: 'inventory' }, cron(few(1)))
    expect(read(host, 'history')[0]).toBe('LAST RUN')
    const series = host.prop('bars', 'series') as (number | null)[]
    expect(series).toHaveLength(48)
    expect(series.slice(0, 47).every((v) => v === null)).toBe(true)
    expect(host.prop('bars', 'selected')).toBe(47)
    host.dispose()
    await schedule({ id: 'inventory' }, cron(few(3)))
    expect(read(host, 'history')[0]).toBe('LAST 3 RUNS')
    expect(host.prop('bars', 'series')).toHaveLength(48)
  })

  it('their times under them', async () => {
    await schedule({ id: 'inventory' })
    expect(host.prop('bars', 'axes')).toBe(true)
    const labels = host.prop('bars', 'labels') as string[]
    expect(labels.at(-1)).toBe('14:15')
    expect(labels.every((l) => /^(\d\d:\d\d)?$/.test(l))).toBe(true)
    await host.select('bars', 47)
    expect(host.prop('bars', 'selected')).toBe(47)
    expect(read(host, 'run-card')[0]).toBe('Passed')
  })
})

it('what it is called with is of the times and the target it has now', async () => {
  const world = cron()
  const hold = new Held('cron::schedules::get')
  await schedule({ id: 'backup' }, world, { hold })
  expect(read(host, 'what').join(' ')).toContain('"full": true')
  hold.hold()
  world.over.backup = { target: { function_id: 'backup::other', namespace: 'default' }, revision: 9 }
  await host.emitObserved('cron::on-schedule-changed', { id: 'backup', change: 'updated' } as never)
  await host.tick(250)
  expect(read(host, 'what').join(' ')).toContain('backup::other')
  expect(read(host, 'what').join(' ')).not.toContain('"full": true')
  await hold.letGo(host)
  expect(read(host, 'what').join(' ')).toContain('"full": true')
})

describe('one that fires more than once a minute', () => {
  it('shows its hours, and the last that failed', async () => {
    const world = cron({
      over: {
        backup: {
          per_day: 8640,
          expression: '*/10 * * * * *',
          description: { kind: 'every', every_ms: 10 * SECOND, phase_ms: 0 },
        },
      },
      runs: {
        backup: {
          hours: [0, 1, 2].map((h) => ({
            from: at(0, 14 - h),
            ok: 360 - h,
            failed: h === 1 ? 2 : 0,
            skipped: 0,
            took_ms: 50,
          })),
          runs: [{ id: 'f'.repeat(32), status: 'failed', scheduled_at: at(0, 13, 12), error: 'disk is full' }],
        },
      },
    })
    await schedule({ id: 'backup' }, world)
    expect(read(host, 'by-hour')).toEqual(['LAST 3 HOURS', '2 failed', 'Failed at 13:12', 'disk is full'])
    expect(host.prop('hours', 'series')).toEqual([358, 361, 360])
    expect(host.prop('hours', 'tones')).toEqual([null, 'danger', null])
    expect(host.storage.get('seen')).toEqual({ backup: at(0, 13, 12) })
  })

  it('its hours are the ones since the oldest kept, the ones with no count left blank', async () => {
    const world = cron({
      over: {
        backup: {
          per_day: 8640,
          expression: '*/10 * * * * *',
          description: { kind: 'every', every_ms: 10 * SECOND, phase_ms: 0 },
        },
      },
      runs: {
        backup: {
          hours: [0, 5, 7].map((h) => ({ from: at(0, 14 - h), ok: 360, failed: 0, skipped: 0, took_ms: 50 })),
          runs: [],
        },
      },
    })
    await schedule({ id: 'backup' }, world)
    expect(read(host, 'by-hour')[0]).toBe('LAST 8 HOURS')
    expect(host.prop('hours', 'series')).toEqual([360, null, 360, null, null, null, null, 360])
  })
})

describe('one of a worker or a chat', () => {
  it('says what cron knows of it, and where it is changed', async () => {
    await schedule({ id: 'certs' })
    expect(read(host, 'sent')).toEqual([
      'RUNS',
      'Fired 10 times since 15 Dec.',
      'Cron only sends the tick: how each run went, the certs worker knows. Set in the worker’s code: change it there.',
    ])
    for (const tag of ['run', 'pause', 'history']) expect(visible(tag)).toBe(false)
    expect(called(host, 'cron::runs::list')).toEqual([])
  })

  it('keeps its page when its worker comes back with a new id', async () => {
    const world = cron({ ids: ['certs'] })
    await schedule({ id: 'certs' }, world)
    world.over.certs = { id: 'certs-2' }
    await host.emitObserved('cron::on-schedule-changed', { change: 'created' })
    await host.tick(200)
    expect(host.find('schedule').props?.title).toBe('certs::check')
    world.ids = []
    await host.emitObserved('cron::on-schedule-changed', { change: 'deleted' })
    await host.tick(200)
    expect(read(host, 'gone')[0]).toBe('This schedule is gone')
  })
})

describe('the tracks, and the column beside them', () => {
  const wide = async (world = cron(), options: Options = {}) => {
    host = await app(world, { ...options, env: { windowClass: 'wide', width: 1200 } })
    await host.mount('root')
  }
  it('one that cannot run says why beside the axis', async () => {
    const broken = {
      broken: 'no expression',
      enabled: false,
      next_at: undefined,
      revision: undefined,
      target: undefined,
    }
    await wide(cron({ over: { backup: broken } }))
    await host.select('tracks', 'backup', null)
    expect(read(host, 'beside')).toEqual(
      expect.arrayContaining([
        'This schedule can’t run',
        'This cron worker can’t read its record: something other than it wrote it, or a newer version did.',
      ]),
    )
    expect(visible('run')).toBe(false)
  })
  it('every schedule on today’s hours, and the one that runs next', async () => {
    await wide()
    expect(host.find('cron').props?.subtitle).toBe('Friday 18 December · 9 schedules · São Paulo time')
    const tracks = host.prop('tracks', 'tracks') as { label: string; marks: object[]; band?: object; note?: string }[]
    expect(tracks).toHaveLength(9)
    expect(tracks[0]).toMatchObject({ label: 'payments::poll', band: { every: 10 * SECOND } })
    expect(tracks.find((t) => t.label === 'certs::check')).toMatchObject({ marks: [], note: 'Next Mon 08:00' })
    expect([host.prop('tracks', 'from'), host.prop('tracks', 'to')]).toEqual([at(0), at(1)])
    expect(read(host, 'together')).toEqual(['03:00, 09:00 and 21:00 each start two jobs'])
    expect(read(host, 'beside')[1]).toBe('Open its page')
    expect(read(host, 'beside')).toContain('LAST 24 RUNS')
    // The column is 320 dp whatever the window: a run's state is under its time there.
    await host.select('tracks', 'inventory', null)
    expect(host.findAll('run-line')).toHaveLength(1)
    // Beside the tracks, as the board has them: Run now first.
    const buttons = host.findAll({ type: 'Button' }).map((n) => n.props?.testTag)
    expect(buttons.filter((t) => ['run', 'pause', 'edit'].includes(String(t)))).toEqual(['run', 'pause', 'edit'])
  })

  it('beside the tracks, the first line says whose it is: a worker by its name, a saved one made by hand', async () => {
    await wide()
    await host.select('tracks', 'invoices', null)
    expect(read(host, 'beside')[0]).toBe('billing worker · Active')
    await host.select('tracks', 'backup', null)
    expect(read(host, 'beside')[0]).toBe('Made by hand · Active')
  })

  it('looking is not opening: the failure stays until its schedule is picked', async () => {
    await wide()
    expect(host.storage.has('seen')).toBe(false)
    await host.select('tracks', 'backup', null)
    expect(read(host, 'beside')).toContain('Back up Postgres')
    expect(host.storage.has('seen')).toBe(false)
    await host.select('tracks', 'inventory', null)
    expect(host.storage.get('seen')).toEqual({ inventory: at(0, 11, 30) })
  })

  it('what takes the place of one that was picked and is gone was not opened', async () => {
    const world = cron()
    await wide(world)
    await host.select('tracks', 'cleanup', null)
    world.ids = world.ids.filter((id) => id !== 'cleanup')
    await host.emitObserved('cron::on-schedule-changed', { id: 'cleanup', change: 'deleted' } as never)
    await host.tick(250)
    expect(read(host, 'beside')).toContain('LAST 24 RUNS')
    expect(host.storage.has('seen')).toBe(false)
  })

  it('nor is one that fires all the time, until it is picked', async () => {
    const bad = { id: 'f'.repeat(32), status: 'failed', scheduled_at: at(0, 13, 12), error: 'disk is full' }
    const hours = [{ from: at(0, 14), ok: 100, failed: 0, skipped: 0, took_ms: 50 }]
    const dense = { per_day: 8640, expression: '*/10 * * * * *', description: { kind: 'custom' } }
    await wide(cron({ ids: ['backup'], over: { backup: dense }, marks: {}, runs: { backup: { hours, runs: [bad] } } }))
    expect(read(host, 'by-hour')).toContain('disk is full')
    expect(host.storage.has('seen')).toBe(false)
    await host.select('tracks', 'backup', null)
    expect(host.storage.get('seen')).toEqual({ backup: at(0, 13, 12) })
  })

  it('zooms: the axis, the load under it and the question follow', async () => {
    await wide()
    await host.select('zoom', 0)
    expect([host.prop('tracks', 'from'), host.prop('tracks', 'to')]).toEqual([at(0, 11), at(0, 17)])
    expect(host.prop('load', 'series')).toHaveLength(36)
    await host.select('zoom', 2)
    expect([host.prop('tracks', 'from'), host.prop('tracks', 'to')]).toEqual([at(0), at(7)])
    expect(host.prop('load', 'series')).toHaveLength(56)
    expect(called(host, 'cron::schedules::fires').at(-1)).toMatchObject({ from: at(0), to: at(7) })
  })

  it('a failure while it is open turns its mark red at once', async () => {
    const world = cron()
    await wide(world)
    const run = { id: 'z'.repeat(32), scheduled_at: at(0, 14, 30), started_at: at(0, 14, 30) }
    await host.tick(4 * MINUTE)
    await runs(host, world, 'inventory', { ...run, status: 'failed', took_ms: 5 })
    const tracks = host.prop('tracks', 'tracks') as { id: string; marks: { at: number; state?: string }[] }[]
    const marks = tracks.find((t) => t.id === 'inventory')?.marks.filter((m) => m.at === at(0, 14, 30))
    expect(marks).toEqual([{ id: run.id, at: at(0, 14, 30), state: 'failed' }])
  })
})
