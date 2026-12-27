/** What cron puts on Home, at each size the gallery offers. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { SECOND } from '../src/model/time'
import { at, NOW } from './data'
import { app, type Cron, called, cron, read, runs } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const CELLS = {
  S: { size: 'S', w: 170, h: 118 },
  M: { size: 'M', w: 352, h: 118 },
  L: { size: 'L', w: 352, h: 300 },
  XL: { size: 'XL', w: 716, h: 300 },
} as const
async function home(id: string, size: keyof typeof CELLS, params: object = {}, world: Cron = cron()) {
  host = await app(world)
  return host.mountWidget(id, params as never, CELLS[size])
}
const visible = (tag: string) => host.findAll(tag).length > 0
const frame = (id: string) => {
  const { title, badge, tone, open, openParams } = host.find(id).props as Record<string, unknown>
  return { title, badge, tone, open, openParams }
}

describe('every widget', () => {
  for (const [id, sizes] of [
    ['next', ['S', 'M']],
    ['today', ['M', 'L', 'XL']],
    ['soon', ['M', 'L']],
    ['last', ['S', 'M', 'L']],
    ['day', ['S', 'L']],
  ] as const) {
    it(`${id} takes its sizes in place`, async () => {
      const inst = await home(id, sizes[0])
      const list = called(host, 'cron::schedules::list').length
      for (const size of sizes) {
        await host.resizeWidget(inst, CELLS[size])
        expect(host.find(id).type).toBe('Widget')
        expect(visible('widget-error'), size).toBe(false)
      }
      expect(called(host, 'cron::schedules::list')).toHaveLength(list)
    })

    it(`${id} says why when the worker does not answer, and recovers`, async () => {
      const world = cron({ broken: { 'cron::schedules::list': new HostError('TIMEOUT', 'no answer') } })
      await home(id, sizes[0], {}, world)
      expect(read(host, 'widget-error')).toHaveLength(1)
      world.broken = {}
      await host.emitObserved('cron::on-schedule-changed', { change: 'created' })
      await host.tick(200)
      expect(visible('widget-error')).toBe(false)
    })

    it(`${id} with nothing scheduled`, async () => {
      await home(id, sizes[0], {}, cron({ ids: [] }))
      expect(visible('widget-empty') || id === 'day').toBe(true)
    })
  }

  it('several on one Home read the schedules once, and their windows once each', async () => {
    host = await app(cron())
    for (const id of ['next', 'next', 'soon', 'day']) await host.mountWidget(id, {}, CELLS.S)
    expect(called(host, 'cron::schedules::list')).toHaveLength(1)
    expect(called(host, 'cron::schedules::fires')).toHaveLength(1)
    expect(host.subscriptions.size).toBe(2)
  })
})

describe('next run', () => {
  it('counts down, and goes on to the one after', async () => {
    await home('next', 'S')
    expect(frame('next')).toMatchObject({ title: 'Sync inventory', open: 'schedule', openParams: { id: 'inventory' } })
    expect([host.prop('next-ring', 'from'), host.prop('next-ring', 'until')]).toEqual([at(0, 14, 15), at(0, 14, 30)])
    // The box is the body's, under the header: the ring takes all of its height.
    expect(host.prop('next-ring', 'size')).toBe(CELLS.S.h)
    await host.tick(at(0, 14, 30) - NOW + SECOND)
    expect(host.prop('next-ring', 'until')).toBe(at(0, 14, 45))
  })

  it('of the schedule that was picked, or why it has none', async () => {
    const world = cron()
    const inst = await home('next', 'M', { schedule: 'cleanup' }, world)
    expect(frame('next').title).toBe('Nightly cleanup')
    expect(host.prop('next-ring', 'until')).toBe(at(1, 3))
    world.over.cleanup = { enabled: false, next_at: undefined }
    await host.emitObserved('cron::on-schedule-changed', { change: 'paused' })
    await host.tick(200)
    expect(read(host, 'widget-empty')).toEqual(['Paused'])
    await host.setWidgetParams(inst, { schedule: 'poll' })
    expect(read(host, 'widget-empty')).toEqual(['Every 10 seconds'])
    await host.setWidgetParams(inst, { schedule: 'deleted-one' })
    expect(read(host, 'widget-empty')).toEqual(['This schedule was deleted'])
  })
})

describe('today', () => {
  it('as many lanes as fit, and what is left to run', async () => {
    const inst = await home('today', 'M')
    // The lanes say what failed; the badge counts it, and the frame stays calm.
    expect(frame('today')).toMatchObject({ badge: '1 failed', tone: 'warning' })
    expect(host.prop('lanes', 'tracks')).toHaveLength(4)
    // The names fit, up to the 40 % of the width the lanes leave them.
    const names = (host.prop('lanes', 'tracks') as { label: string }[]).map((t) => t.label)
    const width = host.prop('lanes', 'labelWidth') as number
    expect(width).toBeGreaterThan(84)
    expect(width).toBeLessThanOrEqual(Math.round(CELLS.M.w * 0.4))
    expect(width).toBeGreaterThanOrEqual(
      Math.min(Math.round(CELLS.M.w * 0.4), 24 + 7 * Math.max(...names.map((n) => n.length))),
    )
    expect([host.prop('lanes', 'from'), host.prop('lanes', 'to')]).toEqual([at(0), at(1)])
    await host.resizeWidget(inst, CELLS.L)
    const labels = (host.prop('lanes', 'tracks') as { label: string }[]).map((t) => t.label)
    // Those that run today; the others have no lane to spend.
    expect(labels).toContain('Back up Postgres')
    expect(labels).not.toContain('certs::check')
  })
})

describe('coming up', () => {
  it('the next runs by time, as many as fit, and the failure below', async () => {
    await home('soon', 'L')
    const rows = host.findAll({ type: 'ListRow' }).map((n) => [n.props?.title, n.props?.time])
    expect(rows).toEqual([
      ['Sync inventory', at(0, 14, 30)],
      ['Back up Postgres', at(0, 15)],
      ['Release freeze reminder', at(0, 16)],
      ['billing::run', at(0, 17, 30)],
    ])
    expect(read(host, 'soon-failed')).toEqual(['Sync inventory failed once, at 11:30'])
  })

  it('a failure of yesterday says so in the sentence', async () => {
    const marks = { cleanup: [{ id: 'f'.padEnd(32, '0'), at: at(-1, 3), status: 'failed' }] }
    host = await app(cron({ ids: ['cleanup'], marks }), { now: at(0, 2, 59) } as never)
    await host.mountWidget('soon', {}, CELLS.L)
    expect(read(host, 'soon-failed')).toEqual(['Nightly cleanup failed once, yesterday at 03:00'])
  })

  it('says the day of one that is not today', async () => {
    await home('soon', 'M', {}, cron({ ids: ['cleanup'], marks: {} }))
    // A phone's cell: the cadence alone, which fits whole.
    expect(read(host, `soon:cleanup@${at(1, 3)}`)).toEqual(['Nightly cleanup', 'Tomorrow · Every day'])
    expect(visible('soon-failed')).toBe(false)
  })

  it('in a wide cell says what each one calls too', async () => {
    host = await app(cron({ ids: ['cleanup', 'inventory'], marks: {} }))
    await host.mountWidget('soon', {}, { size: 'L', w: 600, h: 300 })
    expect(read(host, `soon:cleanup@${at(1, 3)}`)).toEqual(['Nightly cleanup', 'Tomorrow · Every day · cleanup::run'])
    host.dispose()
    host = await app(cron({ ids: ['cleanup', 'inventory'], marks: {} }))
    await host.mountWidget('soon', {}, CELLS.L)
    expect(read(host, `soon:inventory@${at(0, 14, 30)}`)).toEqual(['Sync inventory', 'Every 15 minutes'])
  })
})

describe('last run', () => {
  const last = (status: string, more: object = {}) => ({
    id: `${status}`.padEnd(32, '0'),
    status,
    scheduled_at: at(0, 14, 15),
    started_at: at(0, 14, 15),
    took_ms: 1200,
    ...more,
  })

  it('of any: the latest there was', async () => {
    const world = cron({
      over: {
        inventory: { last: last('ok') },
        cleanup: { last: last('failed', { scheduled_at: at(0, 3), started_at: at(0, 3), error: 'disk is full' }) },
      },
    })
    const inst = await home('last', 'M', {}, world)
    expect(frame('last')).toMatchObject({ title: 'Sync inventory', badge: 'Today at 14:15', open: 'schedule' })
    expect(read(host, 'last-headline')).toEqual(['Passed in 1.2 s'])
    expect(host.prop('last-bars', 'series')).toHaveLength(24)
    await host.setWidgetParams(inst, { schedule: 'cleanup' })
    await host.resizeWidget(inst, CELLS.L)
    expect(frame('last')).toMatchObject({ title: 'Nightly cleanup', tone: 'danger' })
    expect(read(host, 'last-headline')).toEqual(['Failed after 1.2 s'])
    expect(read(host, 'last-note')).toEqual(['disk is full'])
  })

  it('is run from Home, and turns as the run ends', async () => {
    const world = cron({ over: { inventory: { last: last('ok') } } })
    await home('last', 'L', { schedule: 'inventory' }, world)
    await host.press('last-run')
    expect(called(host, 'cron::schedules::run')).toEqual([{ id: 'inventory' }])
    const run = last('failed', { id: 'q'.repeat(32), scheduled_at: undefined, started_at: NOW, error: 'no stock' })
    await runs(host, world, 'inventory', run)
    expect(read(host, 'last-headline')).toEqual(['Failed after 1.2 s'])
    expect(frame('last').tone).toBe('danger')
    await host.tick(SECOND)
    expect(read(host, 'last-note')).toEqual(['no stock.'])
  })

  it('none yet, or none saved', async () => {
    await home('last', 'S', { schedule: 'inventory' })
    expect(read(host, 'widget-empty')).toEqual(['It has not run yet'])
    host.dispose()
    await home('last', 'S')
    expect(read(host, 'widget-empty')).toEqual(['No saved schedule has run yet'])
  })
})

describe('around the clock', () => {
  it('a mark per run of today, and a tap names one', async () => {
    const inst = await home('day', 'S')
    const marks = host.prop('dial', 'marks') as { id: string; minute: number; label: string }[]
    expect(marks.map((m) => m.minute)).toEqual([180, 180, 540, 540, 900, 960, 1050, 1260, 1260])
    await host.resizeWidget(inst, CELLS.L)
    expect(read(host, 'dial-said')).toEqual(['9 runs, besides 2 all day'])
    await host.select('dial', marks[4].id)
    expect(read(host, 'dial-said')).toEqual([marks[4].label])
  })

  it('the ones that run all day are not drawn, and it says so', async () => {
    await home('day', 'L', {}, cron({ ids: ['poll', 'inventory', 'backup'] }))
    expect(read(host, 'dial-said')).toEqual(['4 runs, besides 2 all day'])
    host.dispose()
    await home('day', 'L', {}, cron({ ids: ['poll', 'inventory'] }))
    expect(host.prop('dial', 'marks') ?? []).toEqual([])
    expect(read(host, 'dial-said')).toEqual(['payments::poll and Sync inventory run all day'])
  })
})

describe('the last run of one that fires every few seconds', () => {
  it('draws its hours, which agree with the last run, and opens it or runs it at L', async () => {
    const ok = {
      id: 'g'.padEnd(32, '0'),
      status: 'ok',
      scheduled_at: at(0, 14, 26, 40),
      started_at: at(0, 14, 26, 40),
      took_ms: 200,
    }
    const world = cron({
      ids: ['backup'],
      over: {
        backup: {
          per_day: 8640,
          expression: '*/10 * * * * *',
          description: { kind: 'every', every_ms: 10 * SECOND, phase_ms: 0 },
          last: ok,
        },
      },
      runs: {
        backup: {
          hours: [0, 1, 2].map((h) => ({
            from: at(0, 14 - h),
            ok: 358,
            failed: h === 1 ? 2 : 0,
            skipped: 0,
            took_ms: 50,
          })),
          runs: [{ id: 'f'.repeat(32), status: 'failed', scheduled_at: at(0, 13, 12), error: 'disk is full' }],
        },
      },
    })
    await home('last', 'L', { schedule: 'backup' }, world)
    expect(read(host, 'last-headline')).toEqual(['Passed in 0.2 s'])
    expect(host.prop('last-bars', 'series')).toEqual([358, 360, 358])
    expect(host.prop('last-bars', 'tones')).toEqual([null, 'danger', null])
    expect(read(host, 'last-passed')).toEqual(['1,074 of 1,076 passed in the last 3 hours'])
    expect(visible('last-run')).toBe(true)
    expect(host.prop('last-run', 'kind')).toBe('primary')
  })
})
