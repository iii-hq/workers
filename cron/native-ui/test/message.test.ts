/** What the Chat shows where a schedule was made or changed: from the call, then from the worker. */
import type { MessageCall } from '@iii-dev/native-ui'
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import type { Fires, Json } from '../src/model/api'
import { readClock, readSchedule } from '../src/model/api'
import { HOUR } from '../src/model/time'
import { lineOf, standsOf, toldBy, words } from '../src/model/told'
import { at, clockOf, JOBS, type Job, NOW, savedRow } from './data'
import { app, type Cron, called, cron, read } from './fake'

let host: TestHost
let used = false
afterEach(() => {
  if (!used) return
  used = false
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const STOCK: Job = {
  row: savedRow('stock', 'Check the stock', '0 0 */2 * * *', 12, { kind: 'every', every_ms: 2 * HOUR, phase_ms: HOUR }),
  hours: Array.from({ length: 12 }, (_, i) => i * 2),
}
const world = (more: Partial<Cron> = {}): Cron => {
  const w = cron({ saved: { stock: STOCK }, ...more })
  w.ids.push('stock')
  return w
}
const call = (row: Json, fn = 'create'): MessageCall => ({
  fn: `cron::schedules::${fn}`,
  input: {},
  output: { schedule: row, durable: true } as never,
  state: 'done',
})
async function chat(w: Cron, calls: MessageCall[], width = 660) {
  host = await app(w)
  used = true
  await host.mountMessage('schedule', calls, { w: width })
  await host.settle()
}
const states = () => (host.prop('runs', 'items') as Json[]).map((i) => i.state)

describe('one schedule', () => {
  it('is declared for what makes and changes one, and only reads that one by itself', async () => {
    await chat(world(), [call(STOCK.row)])
    expect(host.ready.messages).toEqual([
      {
        id: 'schedule',
        of: ['create', 'update', 'pause', 'resume', 'skip'].map((f) => `cron::schedules::${f}`),
        when: 'done',
        catalog: 10,
        reads: ['cron::schedules::get', 'cron::schedules::fires'],
      },
    ])
    expect(called(host, 'cron::schedules::list')).toEqual([])
    expect(called(host, 'cron::schedules::fires')[0]).toMatchObject({ ids: ['stock'] })
  })

  it('says what and how often, when next, and has its day as an i for each run', async () => {
    await chat(world({ marks: { stock: [{ id: 'r', at: at(0, 10), status: 'failed' }] } }), [call(STOCK.row)])
    expect(read(host, 'title')).toEqual(['Check the stock, every 2 hours'])
    expect(read(host, 'stands')).toEqual(['Next one today at 16:00. 8 ran today, 1 failed'])
    expect(states()).toEqual([...Array(5).fill('done'), 'failed', 'done', 'done', ...Array(4).fill('pending')])
    expect(host.prop('runs', 'axis')).toEqual(['00:00', '06:00', '12:00', '18:00', '24:00'])
  })

  it('in little room has fewer hours', async () => {
    await chat(world(), [call(STOCK.row)], 300)
    expect(host.prop('runs', 'axis')).toEqual(['00:00', '12:00', '24:00'])
  })

  it('goes on by itself as its time comes', async () => {
    await chat(world(), [call(STOCK.row)])
    await host.tick(at(0, 16) - NOW + 2000)
    await host.settle()
    expect(read(host, 'stands')).toEqual(['Next one today at 18:00. 9 ran today, none failed'])
    expect(states().filter((s) => s === 'pending')).toHaveLength(3)
  })

  it('is paused and resumed where it is', async () => {
    await chat(world(), [call(STOCK.row)])
    expect(host.prop('flip', 'text')).toBe('Pause')
    await host.press('flip')
    await host.settle()
    expect(called(host, 'cron::schedules::pause')).toEqual([{ id: 'stock' }])
    expect([read(host, 'stands'), host.prop('flip', 'text')]).toEqual([['Paused'], 'Resume'])
    expect(host.findAll('runs')).toEqual([])
    await host.tick(700)
    await host.press('flip')
    await host.settle()
    expect(called(host, 'cron::schedules::resume')).toEqual([{ id: 'stock' }])
    expect(states()).toHaveLength(12)
  })

  it('pressed twice quickly is paused, not paused and resumed', async () => {
    await chat(world(), [call(STOCK.row)])
    await host.press('flip')
    // The answer is there before the second click.
    await host.tick(150)
    expect([host.prop('flip', 'text'), host.prop('flip', 'loading')]).toEqual(['Resume', true])
    await host.press('flip').catch(() => {})
    await host.settle()
    expect(called(host, 'cron::schedules::resume')).toEqual([])
    expect(read(host, 'stands')).toEqual(['Paused'])
    // Then it is a button again.
    await host.tick(700)
    expect([host.prop('flip', 'text'), host.prop('flip', 'loading')]).toEqual(['Resume', false])
    await host.press('flip')
    await host.settle()
    expect(called(host, 'cron::schedules::resume')).toEqual([{ id: 'stock' }])
  })

  it('that could not be paused says why, and stays', async () => {
    const w = world({ broken: { 'cron::schedules::pause': new HostError('STATE_UNAVAILABLE', 'no state') } })
    await chat(w, [call(STOCK.row)])
    await host.press('flip')
    await host.settle()
    expect(JSON.stringify(host.toasts)).toContain('Couldn’t pause Check the stock')
    expect(host.prop('flip', 'text')).toBe('Pause')
  })

  it('that was deleted since says so, with nothing to press', async () => {
    await chat(world(), [call({ ...STOCK.row, id: 'gone' })])
    expect(read(host, 'stands')).toEqual(['Deleted'])
    expect([host.findAll('flip'), host.findAll('open')]).toEqual([[], []])
  })

  it('opens at its own page', async () => {
    await chat(world(), [call(STOCK.row)])
    await host.press('open')
    expect(host.deck.map((c) => [c.name, c.params]).at(-1)).toEqual(['schedule', { id: 'stock' }])
  })

  it('hears of its own runs, and of no other’s', async () => {
    await chat(world(), [call(STOCK.row)])
    const asked = () => called(host, 'cron::schedules::get').length
    const run = { id: 'x', status: 'ok', scheduled_at: at(0, 14), started_at: at(0, 14) }
    await host.emitObserved('cron::on-run', { schedule_id: 'inventory', run })
    await host.tick(500)
    expect(asked()).toBe(1)
    await host.emitObserved('cron::on-run', { schedule_id: 'stock', run })
    await host.tick(500)
    expect(asked()).toBe(2)
  })
})

describe('several of one answer', () => {
  it('are a list, each as it was left', async () => {
    const digest = JOBS.digest.row
    await chat(world(), [call(STOCK.row), call(digest), call({ ...STOCK.row, enabled: false }, 'pause')])
    const rows = host.findAll({ type: 'ListRow' }).map((r) => [host.prop(r.id, 'title'), host.prop(r.id, 'subtitle')])
    expect(rows).toEqual([
      ['Check the stock, every 2 hours', 'Paused'],
      ['Summarise open PRs, weekdays at 09:00 in São Paulo', undefined],
    ])
  })
})

describe('what is shown of a schedule', () => {
  const clock = readClock(clockOf())
  const of = (row: Json) => readSchedule(row) as NonNullable<ReturnType<typeof readSchedule>>
  const fires = (list: number[], marks: Json[] = []): Fires =>
    ({ id: 'x', at: list, band: null, marks: marks.map((m) => ({ count: 1, until: null, ...m })) }) as unknown as Fires
  const hours = (from: number, n: number, step: number) => Array.from({ length: n }, (_, i) => from + i * step * HOUR)

  it('never what it calls with, or what it asks an agent', () => {
    const secret = { function_id: 'shop::check', input: { note: 'hush' } }
    expect(JSON.stringify(toldBy(call({ ...STOCK.row, target: secret })))).not.toContain('hush')
    const agent = { agent: { prompt: 'hush' } }
    expect(JSON.stringify(toldBy(call({ ...STOCK.row, target: agent })))).not.toContain('hush')
    expect(toldBy({ output: { deleted: true } })).toBeNull()
  })

  it('made today: from then on, and what was before it isn’t there', () => {
    const s = of({ ...STOCK.row, since: at(0, 13, 10), next_at: at(0, 16) })
    const line = lineOf(s, fires(hours(at(0), 24, 2)), clock, NOW, 8)
    expect(line?.items).toHaveLength(12)
    expect(line?.items[0].state).toBe('done')
    expect(line?.axis).toEqual(['13:00', '19:00', '01:00', '07:00', '13:00'])
    expect(standsOf(s, fires(hours(at(0), 24, 2)), clock, NOW)).toBe(
      'Next one today at 16:00. 1 ran today, none failed',
    )
  })

  it('four times a day: each with its time', () => {
    const s = of({ ...JOBS.backup.row, next_at: at(0, 15) })
    const line = lineOf(s, fires([3, 9, 15, 21].map((h) => at(0, h))), clock, NOW, 8)
    expect(line).toEqual({
      axis: null,
      items: [
        { state: 'done', label: '03:00' },
        { state: 'done', label: '09:00' },
        { state: 'pending', label: '15:00' },
        { state: 'pending', label: '21:00' },
      ],
    })
  })

  it('once a day: the days of a week, without the ones it rests', () => {
    const s = of({ ...JOBS.digest.row, next_at: at(3, 9) })
    const line = lineOf(s, fires([0, 3, 4, 5, 6].map((d) => at(d, 9))), clock, NOW, 8)
    expect(line?.items).toEqual([
      { state: 'done', label: 'Today' },
      ...['Mon', 'Tue', 'Wed', 'Thu'].map((label) => ({ state: 'pending', label })),
    ])
    const weekly = of({ ...JOBS.certs.row, next_at: at(3, 8) })
    expect(lineOf(weekly, fires([at(3, 8)]), clock, NOW, 8)).toBeNull()
    expect(standsOf(weekly, fires([at(3, 8)]), clock, NOW)).toBe('Next one Mon 08:00')
  })

  it('every 15 minutes: an i for each hour, with the worst of it', () => {
    const s = of({ ...JOBS.inventory.row, next_at: at(0, 14, 30) })
    const all = hours(at(0), 96, 0.25)
    const line = lineOf(s, fires(all, [{ id: 'r', at: at(0, 11, 30), status: 'failed' }]), clock, NOW, 8)
    expect(line?.items).toHaveLength(24)
    expect(line?.items.map((i) => i.state).slice(10, 16)).toEqual([
      'done',
      'failed',
      'done',
      'done',
      'pending',
      'pending',
    ])
  })

  it('a run that is skipped is there, faint', () => {
    const s = of({ ...STOCK.row, next_at: at(0, 18), skipped_at: at(0, 16), skipped_by: { name: 'agent' } })
    const f = fires(hours(at(0), 24, 2).filter((t) => t !== at(0, 16)))
    expect(lineOf(s, f, clock, NOW, 8)?.items[8].state).toBe('skipped')
    expect(standsOf(s, f, clock, NOW)).toBe(
      'Skips the one today at 16:00. Next one today at 18:00. 8 ran today, none failed',
    )
  })

  it('in words says the same on any day', () => {
    const once = { ...JOBS.freeze.row, origin: 'saved', revision: 1 }
    const told = [STOCK.row, once].map((r) => toldBy(call(r))).filter((t) => !!t)
    expect(words(told)).toBe('Check the stock, every 2 hours\nRelease freeze reminder, once, 18 Dec 2026 at 19:00 UTC')
  })
})
