/** The week by hour (C7). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, type Cron, called, cron, read } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function week(world: Cron = cron(), options: Parameters<typeof app>[1] = {}) {
  host = await app(world, options)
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
