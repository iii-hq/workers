/** The week by hour (C7). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import type { Listing, Window } from '../src/model/api'
import { MINUTE } from '../src/model/time'
import { week as week_, weekWindow } from '../src/model/week'
import { at, JOBS, listing, savedRow } from './data'
import { app, type Cron, called, cron, read } from './fake'

let host: TestHost
/** Whether the test opened the app: one of the model alone does not. */
let opened = false
afterEach(() => {
  if (!opened) return
  opened = false
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function week(world: Cron = cron(), options: Parameters<typeof app>[1] = {}) {
  host = await app(world, options)
  opened = true
  await host.mount('week')
}
const visible = (tag: string) => host.findAll(tag).length > 0 && host.find(tag).props?.visible !== false
const on = (tag: string) => host.prop(tag, 'selected') === true

describe('the week', () => {
  it('seven rows of hours, without the ones that fire all the time', async () => {
    await week()
    expect(host.prop('grid', 'rows')).toHaveLength(7)
    const cells = host.prop('grid', 'cells') as object[]
    expect(cells.length).toBeLessThanOrEqual(168)
    expect(['switch:poll', 'switch:inventory', 'switch:backup'].map(on)).toEqual([false, false, true])
    const before = JSON.stringify(host.prop('grid', 'cells'))
    await host.press('switch:inventory')
    expect(on('switch:inventory')).toBe(true)
    expect(JSON.stringify(host.prop('grid', 'cells'))).not.toBe(before)
    // Turned here, not asked again.
    expect(called(host, 'cron::schedules::fires')).toHaveLength(1)
  })

  it('opens at the first hour ahead where two start together, else at now', async () => {
    await week()
    expect(host.prop('grid', 'selected')).toEqual([0, 21])
    expect(read(host, 'hour-title')).toEqual(['Friday 18, 21:00'])
    host.dispose()
    await week(cron({ ids: ['cleanup'] }))
    expect(host.prop('grid', 'selected')).toEqual([0, 14])
  })

  it('an hour says what starts in it, and opens it', async () => {
    await week()
    expect(visible('no-hour')).toBe(false)
    await host.select('grid', 3, 8)
    expect(read(host, 'hour').slice(0, 5)).toEqual([
      'Monday 21, 08:00',
      '1 run in this hour',
      'certs::check',
      'Mondays, certs::check',
      'New schedule, Mon 08:15',
    ])
    await host.press('hour:certs')
    expect(host.deck.at(-1)?.params).toEqual({ id: 'certs' })
  })

  it('a new one starts from the hour that was picked', async () => {
    await week()
    // Edge to edge in the column, as the board draws them.
    expect(host.prop('go-quiet', 'alignSelf')).toBe('stretch')
    await host.press('go-quiet')
    expect(host.prop('new-here', 'alignSelf')).toBe('stretch')
    const button = host.prop('new-here', 'text') ?? read(host, 'new-here')[0]
    await host.press('new-here')
    const params = host.deck.at(-1)?.params as { days: number[]; time: string }
    expect(host.deck.at(-1)?.name).toBe('new')
    expect(button).toContain(params.time)
  })
})

it('an hour that the clock jumps over is empty, and one that comes twice counts both', () => {
  const inHour = (offsets: Listing['clock']['offsets'], now: number) => {
    const clock = { timezone: 'America/New_York', now, offsets }
    const l = { ...listing(['poll'], now), clock }
    const { from, to } = weekWindow(clock, now)
    const band = { everyMs: 10 * MINUTE, count: 0, spans: [{ from, to: to - 1 }] }
    const window = { from, to, clock, fires: new Map([['poll', { at: [], band, marks: [], knownFrom: null }]]) }
    return week_(l, window as unknown as Window, new Map(), new Set(), now)
      .hours.slice(0, 5)
      .map((all) => all.reduce((n, one) => n + one.runs, 0))
  }
  // New York, 14 March and 7 November 2027.
  const [ahead, back] = [Date.UTC(2027, 2, 14, 7), Date.UTC(2027, 10, 7, 6)]
  const [winter, summer] = [-5 * 3600, -4 * 3600]
  const spring = [
    { from: 0, seconds: winter },
    { from: ahead, seconds: summer },
  ]
  const autumn = [
    { from: 0, seconds: summer },
    { from: back, seconds: winter },
  ]
  expect(inHour(spring, ahead - 90 * MINUTE)).toEqual([6, 6, 0, 6, 6])
  expect(inHour(autumn, back - 90 * MINUTE)).toEqual([6, 12, 6, 6, 6])
})

it('only what has a switch starts off', async () => {
  const often = Array.from({ length: 45 }, (_, i) => `often${i}`)
  for (const id of often) {
    const description = { kind: 'every', every_ms: 30 * MINUTE, phase_ms: 0 }
    JOBS[id] = { row: savedRow(id, `Often ${id.slice(5)}.`, '0 */30 * * * *', 48, description), every: 30 * MINUTE }
  }
  try {
    await week(cron({ ids: ['backup', ...often] }))
    const switches = often.filter((id) => host.findAll(`switch:${id}`).length > 0)
    expect(switches).toHaveLength(40)
    expect(switches.some((id) => on(`switch:${id}`))).toBe(false)
    const shown = JSON.stringify(host.prop('grid', 'cells'))
    expect(often.filter((id) => shown.includes(`Often ${id.slice(5)}.`))).toEqual(
      often.filter((id) => !switches.includes(id)),
    )
  } finally {
    for (const id of often) delete JOBS[id]
  }
})

const other = [{ id: 'sweep', origin: 'code', owner: { kind: 'worker' }, at: at(1, 3, 10) }]

describe('two that start together', () => {
  const clash = async (world = cron(), options: Parameters<typeof app>[1] = {}) => {
    await week(world, options)
    // Back up Postgres and Nightly cleanup, tomorrow at 03:00.
    await host.select('grid', 1, 3)
  }

  it('the rarest one is moved, and the toast takes it back', async () => {
    let undo = false
    const world = cron()
    await clash(world, { ui: { toast: () => undo } })
    expect(read(host, 'clash')[0]).toBe('They start at the same second')
    await host.press('move')
    const writes = () => called(host, 'cron::schedules::update')
    expect(writes()).toEqual([
      { id: 'cleanup', revision: 3, expression: '0 10 3 * * *', timezone: 'America/Sao_Paulo' },
    ])
    expect(host.toasts.at(-1)).toMatchObject({ text: 'Nightly cleanup starts 10 minutes later', action: 'Undo' })
    undo = true
    world.over = {}
    await host.press('move')
    expect(writes().at(-1)).toEqual({
      id: 'cleanup',
      revision: 5,
      expression: '0 0 3 * * *',
      timezone: 'America/Sao_Paulo',
    })
    expect(host.toasts.at(-1)?.text).toBe('Nightly cleanup is back at its time')
  })

  it('is not moved to a time that another one took meanwhile', async () => {
    let taken: typeof other = []
    await clash(cron({ clashes: () => taken }))
    expect(visible('move')).toBe(true)
    taken = other
    await host.press('move')
    expect(called(host, 'cron::schedules::update')).toHaveLength(0)
    expect(visible('move')).toBe(false)
    expect(read(host, 'clash')[1]).toMatch(/^That time is not free any more/)
  })

  it('stays where it is when nobody can say whether the time is free, and can be moved again', async () => {
    const world = cron()
    await clash(world)
    world.broken['cron::schedules::preview'] = new HostError('TIMEOUT', 'no answer')
    await host.press('move')
    expect(called(host, 'cron::schedules::update')).toHaveLength(0)
    expect(host.toasts.at(-1)?.text).toMatch(/^Couldn’t move Nightly cleanup: /)
    world.broken = {}
    await host.press('move')
    expect(called(host, 'cron::schedules::update')).toHaveLength(1)
  })

  it('is offered a time when nothing else starts, or none', async () => {
    await clash(cron({ clashes: (expression) => (expression.startsWith('0 10 ') ? other : []) }))
    expect(read(host, 'clash')).toContain('Move it by 20 min')
    await host.press('move')
    expect(called(host, 'cron::schedules::update')[0].expression).toBe('0 20 3 * * *')
    host.dispose()
    await clash(cron({ clashes: () => other }))
    expect(visible('move')).toBe(false)
    expect(read(host, 'clash')[1]).toMatch(/^A few minutes later they would start with another one/)
  })

  it('both set in code: it says where they are changed', async () => {
    const code = { origin: 'code', name: undefined, revision: undefined }
    await clash(cron({ over: { backup: code, cleanup: code } }))
    expect(visible('move')).toBe(false)
    expect(read(host, 'clash')[1]).toMatch(/^Their times are set in the code/)
  })
})

it('a week that cannot be read says why', async () => {
  await week(cron({ broken: { 'cron::schedules::fires': new HostError('TIMEOUT', 'no answer') } }))
  expect(read(host, 'error')[0]).toBe('Couldn’t read the week')
})

it('on a wide window the hour is beside the grid', async () => {
  await week(cron(), { env: { windowClass: 'wide' } })
  await host.select('grid', 0, 15)
  expect(read(host, 'hour')[0]).toBe('Friday 18, 15:00')
})
