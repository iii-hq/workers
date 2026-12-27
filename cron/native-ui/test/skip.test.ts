/** A run somebody asked to skip: on the board (C1), the schedule (C4), the tracks (C6), the week (C7) and the dial. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { SECOND } from '../src/model/time'
import { at, NOW } from './data'
import { app, type Cron, called, cron, INVENTORY_RUNS, read, runs } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const SKIP = 'cron::schedules::skip'
/** A List's item carries an enum as its number. */
const MUTED = 2
const AGENT = { name: 'agent', session_id: 's-1' }

async function page(world: Cron, name: string, params = {}, options: Parameters<typeof app>[1] = {}) {
  host = await app(world, options)
  await host.mount(name, params)
}
/** What the worker says after a change, and the second reading it brings. */
async function changed(change: string, id: string) {
  await host.emitObserved('cron::on-schedule-changed', { change, id })
  await host.tick(200)
}
/** `id` with its next fire skipped, as the worker has it. */
const skipping = (id: string, skipped_at: number, next_at: number | undefined, by: object = AGENT): Cron =>
  cron({ over: { [id]: { skipped_at, next_at, skipped_by: by } } })
const rows = () => host.items('board') as unknown as Record<string, unknown>[]
const visible = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)

describe('the board', () => {
  it('skips the next run, counts down to the one after, and takes it back', async () => {
    await page(cron(), 'root')
    expect(host.prop('next-skip', 'text')).toBe('Skip')
    await host.press('next-skip')
    expect(called(host, SKIP)).toEqual([{ id: 'inventory', scheduled_at: at(0, 14, 30) }])
    expect(host.toasts.at(-1)?.text).toBe('Sync inventory skips 14:30')
    await changed('skipped', 'inventory')
    expect(host.prop('next-left', 'until')).toBe(at(0, 14, 45))
    // It waits since the run before the one that does not happen.
    expect(host.prop('next-bar', 'from')).toBe(at(0, 14, 15))
    expect(host.prop('next-skip', 'text')).toBe('Undo skip')
    expect(host.find('skipped:inventory').props).toMatchObject({ time: at(0, 14, 30), title: 'Sync inventory' })
    expect(read(host, 'skipped')).toEqual(['Sync inventory', 'Skipped on request'])

    await host.press('next-skip')
    expect(called(host, SKIP)[1]).toEqual({ id: 'inventory', scheduled_at: at(0, 14, 30), undo: true })
    expect(host.toasts.at(-1)?.text).toBe('Sync inventory runs at 14:30 after all')
    await changed('unskipped', 'inventory')
    expect([host.prop('next-left', 'until'), visible('skipped')]).toEqual([at(0, 14, 30), false])
  })

  it('when another one runs next, the way back stays in sight', async () => {
    const world = skipping('backup', at(0, 14, 28), at(0, 21))
    await page(world, 'root')
    expect(host.prop('next-name', 'text')).toBe('Sync inventory')
    expect(read(host, 'skipped')).toEqual(['Back up Postgres', 'Skipped by an agent', 'Undo skip'])
    await host.press('undo:backup')
    expect(called(host, SKIP)).toEqual([{ id: 'backup', scheduled_at: at(0, 14, 28), undo: true }])
  })

  it('a later one is in its place among the rows, muted, and counts down to nothing', async () => {
    await page(skipping('backup', at(0, 15), at(0, 21)), 'root')
    const row = rows().find((r) => r.key === 'backup@skip')
    expect(row).toMatchObject({ title: 'Back up Postgres', detail: 'Skipped by an agent', at: at(0, 15) })
    expect([row?.until, row?.timeTone]).toEqual([null, MUTED])
    expect(rows().filter((r) => r.at === at(0, 15))).toHaveLength(1)
    expect(visible('skipped')).toBe(false)
  })

  it('one that runs once and is skipped has not ended', async () => {
    const once = { origin: 'saved', revision: 1, skipped_at: at(0, 16), next_at: undefined }
    await page(cron({ ids: ['freeze'], over: { freeze: once } }), 'root')
    expect(visible('next-run')).toBe(false)
    expect(read(host, 'skipped')).toEqual(['Release freeze reminder', 'Skipped on request', 'Undo skip'])
    expect(rows()).toEqual([])
    const world = cron({ ids: ['freeze'], over: { freeze: { ...once, skipped_at: at(2, 16) } } })
    host.dispose()
    await page(world, 'root')
    expect(read(host, 'skipped')[1]).toBe('Sun 20 · Skipped on request')
  })

  it('when its time comes the row goes, and the next run is as it was', async () => {
    const world = skipping('inventory', at(0, 14, 30), at(0, 14, 45))
    await page(world, 'root')
    await host.tick(at(0, 14, 30) - NOW + SECOND)
    const run = { id: 'k'.repeat(32), status: 'skipped', scheduled_at: at(0, 14, 30), on_request: true }
    await runs(host, world, 'inventory', run)
    expect(visible('skipped')).toBe(false)
    expect(host.prop('next-left', 'until')).toBe(at(0, 14, 45))
    expect(host.prop('next-skip', 'text')).toBe('Skip')
    // Nobody failed.
    expect(read(host, 'failures').join(' ')).not.toContain('14:30')
  })

  it('too late is said, and what is there is read again', async () => {
    const world = cron({ broken: { [SKIP]: new HostError('TOO_LATE', 'the time 2026-12-18 14:30:00 -03 has come') } })
    await page(world, 'root')
    await host.press('next-skip')
    expect(host.toasts.at(-1)?.text).toBe('Couldn’t skip Sync inventory: Its time has come already')
    expect(called(host, 'cron::schedules::list')).toHaveLength(2)
  })

  it('is not offered for one set in code, of a chat, or that fires all the time', async () => {
    const menu = () => (host.menus.at(-1) as { actions: { label: string }[] }).actions.map((a) => a.label)
    const dense = { origin: 'saved', revision: 1 }
    await page(cron({ ids: ['poll', 'freeze', 'invoices'], over: { poll: dense } }), 'root')
    expect(host.prop('next-name', 'text')).toBe('Release freeze reminder')
    expect(visible('next-skip')).toBe(false)
    await host.longPress('live:poll')
    expect(menu()).toEqual(['Open', 'Run now', 'Pause', 'Edit', 'Delete'])
  })
})

describe('the schedule', () => {
  const next = () => host.findAll({ type: 'Timestamp' }, { within: host.find('next').id }).map((n) => n.props?.at)

  it('has the skipped time first, said so, and the way back', async () => {
    await page(skipping('inventory', at(0, 14, 30), at(0, 14, 45)), 'schedule', { id: 'inventory' })
    expect(next()).toEqual([at(0, 14, 30), at(0, 14, 45), at(0, 15)])
    expect(read(host, 'next')).toEqual(['NEXT', 'Skipped by an agent', 'Undo skip'])
    await host.press('skip-next')
    await changed('unskipped', 'inventory')
    expect(read(host, 'next')).toEqual(['NEXT', 'Skip the next run'])
    await host.press('skip-next')
    expect(called(host, SKIP).map((c) => c.undo)).toEqual([true, undefined])
  })

  it('its history says who asked, and it is no failure', async () => {
    const world = cron({ ids: ['cleanup'] })
    const skipped = { status: 'skipped', scheduled_at: at(0, 14, 26), skipped_by: AGENT }
    world.runs.cleanup = { runs: [{ id: 'a'.repeat(32), ...skipped }] }
    await page(world, 'schedule', { id: 'cleanup' })
    expect(read(host, 'run-card').slice(0, 2)).toEqual([
      'Skipped by an agent',
      'An agent asked for it not to run. Nothing was called.',
    ])
    // An event says that somebody asked, and not who: that is read.
    const run = { id: 'b'.repeat(32), status: 'skipped', scheduled_at: at(0, 14, 27) }
    world.runs.cleanup = { runs: [{ ...run, skipped_by: { name: 'iii app' } }] }
    await host.emitObserved('cron::on-run', { schedule_id: 'cleanup', run: { ...run, on_request: true } })
    expect(read(host, 'run-note')).toEqual(['Reading who asked…'])
    await host.tick(SECOND)
    expect(read(host, 'run-card').slice(0, 2)).toEqual([
      'Skipped on request',
      'iii app asked for it not to run. Nothing was called.',
    ])
    expect((host.prop('bars', 'tones') as unknown[]).at(-1)).toBeNull()
  })

  it('one the run before it was still going at is told apart', async () => {
    const world = cron({ ids: ['cleanup'] })
    world.runs.cleanup = { runs: [{ id: 'a'.repeat(32), status: 'skipped', scheduled_at: at(0, 3) }] }
    await page(world, 'schedule', { id: 'cleanup' })
    expect(read(host, 'run-card').slice(0, 2)).toEqual(['Skipped', 'The run before it was still going.'])
  })
})

describe('the tracks', () => {
  const wide = { env: { windowClass: 'wide' } } as const
  type Lane = { id: string; detail: string; marks: { id: string; at: number; state?: string }[] }
  const lane = (id: string) => (host.prop('tracks', 'tracks') as Lane[]).find((t) => t.id === id) as Lane

  it('a skip to come is hollow as a missed one is, and the lane says which it is', async () => {
    await page(skipping('backup', at(0, 15), at(0, 21)), 'root', {}, wide)
    expect(lane('backup').detail).toBe('15:00 skipped by an agent · Every 6 hours')
    expect(lane('backup').marks.map((m) => [m.at, m.state])).toEqual([
      [at(0, 3), undefined],
      [at(0, 9), undefined],
      [at(0, 15), 'missed'],
      [at(0, 21), undefined],
    ])
    expect(read(host, 'together').join()).not.toContain('15:00')
  })

  it('a tap on a mark tells, beside, a skip from a fire missed while this was off', async () => {
    const [skipped, missed] = [
      { id: 'a'.repeat(32), status: 'skipped', skipped_by: { name: 'iii app' } },
      { id: 'b'.repeat(32), status: 'missed' },
    ]
    const world = cron({
      marks: { backup: [{ ...skipped, at: at(0, 9) }].concat([{ ...missed, at: at(0, 3) } as never]) },
      runs: {
        inventory: INVENTORY_RUNS,
        backup: {
          runs: [
            { ...skipped, scheduled_at: at(0, 9) },
            { ...missed, scheduled_at: at(0, 3) },
          ],
        },
      },
    })
    await page(world, 'root', {}, wide)
    expect(lane('backup').detail).toBe('09:00 skipped on request · Every 6 hours')
    expect(lane('backup').marks.filter((m) => m.state === 'missed')).toHaveLength(2)
    await host.select('tracks', 'backup', missed.id)
    expect(read(host, 'run-card').slice(0, 2)).toEqual([
      'Missed',
      'The computer, the engine or the cron worker was off.',
    ])
    await host.select('tracks', 'backup', skipped.id)
    expect(read(host, 'run-card').slice(0, 2)).toEqual([
      'Skipped on request',
      'iii app asked for it not to run. Nothing was called.',
    ])
    // One that went well is a time on the lane, and its run is found by it.
    await host.select('tracks', 'inventory', String(at(0, 10)))
    expect(read(host, 'run-card').slice(0, 2)).toEqual(['Passed', '1.2 s'])
  })
})

describe('the week by hour', () => {
  it('a muted dot and the word, in an hour that is still free', async () => {
    const world = skipping('cleanup', at(1, 3), at(2, 3))
    world.ids = ['cleanup', 'backup']
    await page(world, 'week')
    type Cell = { r: number; c: number; dots?: string[]; tone?: string; label: string }
    const cell = (r: number, c: number) =>
      (host.prop('grid', 'cells') as Cell[]).find((x) => x.r === r && x.c === c) as Cell
    expect(cell(1, 3)).toMatchObject({
      label: 'Saturday 03:00, Back up Postgres and Nightly cleanup skipped by an agent',
    })
    expect([cell(1, 3).dots?.length, cell(1, 3).dots?.at(-1), cell(1, 3).tone]).toEqual([2, 'none', undefined])
    expect(cell(2, 3).tone).toBe('warning')
    await host.select('grid', 1, 3)
    expect(read(host, 'hour-runs')).toEqual(['1 run in this hour'])
    expect(host.find('hour:cleanup:skipped').props).toMatchObject({ time: at(1, 3), subtitle: 'Skipped by an agent' })
    expect(visible('clash')).toBe(false)
  })
})

describe('the widgets', () => {
  it('the dial says which it is, and what comes next leaves it out', async () => {
    host = await app(skipping('backup', at(0, 15), at(0, 21)))
    await host.mountWidget('day', { size: 'L' })
    type Mark = { minute: number; state?: string; label: string }
    const mark = (host.prop('dial', 'marks') as Mark[]).find((m) => m.minute === 15 * 60)
    expect(mark).toMatchObject({ state: 'missed', label: 'Back up Postgres, 15:00, skipped by an agent' })
    await host.mountWidget('soon', { size: 'L' })
    const times = host.findAll({ type: 'ListRow' }).map((n) => n.props?.time)
    expect(times).toContain(at(0, 14, 30))
    expect(times).not.toContain(at(0, 15))
  })
})
