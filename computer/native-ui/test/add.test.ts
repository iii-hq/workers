/** Opening a computer (D17). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { DESK, SANDBOX } from './data'
import { acme, app, called, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function add(world: World = acme({ sessions: [SANDBOX, DESK] })): Promise<World> {
  host = await app(world)
  await host.mount('root')
  await host.tick(10)
  await host.press('add')
  await host.tick(10)
  return world
}
const starts = () => called(host, 'computer::sessions::start')

describe('open a computer', () => {
  it('starts at the computer the engine runs on, and at a sandbox once that is open', async () => {
    await add()
    expect(host.prop('choose-native', 'selected')).toBe(true)
    await host.press('open')
    await host.tick(100)
    expect(starts()).toEqual([{ native: true }])
    host.dispose()
    await add(acme())
    expect(host.prop('choose-sandbox', 'selected')).toBe(true)
    expect(host.prop('image', 'value')).toBe('desktop')
    await host.press('open')
    await host.tick(100)
    expect(starts()).toEqual([{ image: 'desktop' }])
    expect(host.deck.map((c) => c.name)).toEqual(['root', 'live'])
  })

  it('the engine’s own computer, by the name of its system, and what macOS still has to allow', async () => {
    const world = await add()
    world.broken['computer::look'] = new HostError(
      'handler_error',
      'macOS Screen Recording permission is missing for this process',
    )
    expect(host.prop('choose-native', 'title')).toBe('This Mac')
    await host.press('choose-native')
    expect(host.prop('open', 'text')).toBe('Open This Mac')
    await host.press('open')
    await host.tick(100)
    // It isn't left open without a screen.
    expect(called(host, 'computer::sessions::stop')).toEqual([{ session_id: 'c9' }])
    const steps = host.prop('steps', 'items') as { state: string; detail?: string }[]
    expect(steps.map((s) => s.state)).toEqual(['done', 'failed', 'pending', 'pending'])
    expect(steps[1].detail).toMatch(/Privacy & Security, Screen Recording/)
    expect(host.prop('open', 'text')).toBe('I turned it on, check again')
  })

  it('a sandbox that does not start says why, in words', async () => {
    const world = await add()
    const said = { type: 'config', code: 'S100', message: 'image "desktop" is not in custom_images', retryable: false }
    world.start = () => {
      throw new HostError('handler_error', `sandbox::create(desktop) failed: remote error: ${JSON.stringify(said)}`)
    }
    await host.press('choose-sandbox')
    await host.press('open')
    await host.tick(100)
    expect(host.prop('failure', 'text')).toBe(`The sandbox didn’t start. ${said.message}`)
  })

  it('one that is open can’t be opened twice', async () => {
    await add(acme())
    expect(host.prop('choose-native', 'enabled')).toBe(false)
    expect(read(host, 'choose-native')).toContain('Open')
  })

  it('another computer needs a whole address, and says why it didn’t answer', async () => {
    const world = await add()
    await host.press('choose-remote')
    await host.type('address', 'front-desk')
    await host.press('open')
    expect(host.prop('address', 'error')).toMatch(/^Write the whole address/)
    expect(starts()).toEqual([])
    world.start = () => {
      throw new HostError('handler_error', 'session cap reached (2); stop one first')
    }
    await host.type('address', 'ws://front-desk.acme.internal:8000')
    await host.press('open')
    await host.tick(100)
    expect(starts()).toEqual([{ endpoint: 'ws://front-desk.acme.internal:8000' }])
    expect(host.prop('failure', 'text')).toMatch(/^2 computers are open, the most this worker allows/)
    expect(host.prop('open', 'text')).toBe('Try again')
    expect(visible(host, 'steps')).toBe(false)
  })
})
