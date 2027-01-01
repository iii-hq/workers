import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { deviceKey, isMissingFunction, missingRoom, parseDeviceKey, runtimeLabel, WORKERS } from './api'
import { anyArrived, readDevices } from './devices'

const device = (udid: string) => ({
  udid,
  name: udid,
  state: 'Shutdown',
  runtime: '',
  device_type: '',
  available: true,
})

/** An engine where each worker lists its devices, fails, or is missing. */
function engine(answers: Record<string, unknown>) {
  const calls: { fn: string; tenant: unknown }[] = []
  const call = async (fn: string, payload: { tenant?: unknown }) => {
    calls.push({ fn, tenant: payload.tenant })
    const answer = answers[fn.split('::')[0]]
    if (answer instanceof Error) throw answer
    if (!answer) throw Object.assign(new Error(`function_not_found: ${fn}`), { code: 'function_not_found' })
    return { devices: answer }
  }
  return { iii: { call } as unknown as ExtensionIii, calls }
}

describe('readDevices', () => {
  it('lists both workers’ devices and says whose each is', async () => {
    const { iii } = engine({ 'ios-simulator': [device('U1')], android: [device('Pixel_7')] })
    const found = await readDevices(iii, 'default', WORKERS)
    expect(found.devices.map((d) => [d.worker, d.udid])).toEqual([
      ['ios-simulator', 'U1'],
      ['android', 'Pixel_7'],
    ])
    expect(found.problems).toEqual([])
  })

  it('leaves out a worker that isn’t installed, without a word', async () => {
    const { iii } = engine({ android: [device('Pixel_7')] })
    const found = await readDevices(iii, 'default', WORKERS)
    expect(found.workers).toEqual(['android'])
    expect(found.missing).toEqual(['ios-simulator'])
    expect(found.problems).toEqual([])
  })

  it('keeps one worker’s devices when the other fails, and says why it did', async () => {
    const { iii } = engine({ 'ios-simulator': [device('U1')], android: new Error('no Android tools found') })
    const found = await readDevices(iii, 'default', WORKERS)
    expect(found.devices).toHaveLength(1)
    expect(found.problems[0]).toMatchObject({ worker: 'android', detail: expect.stringContaining('no Android tools') })
  })

  it('asks only ios-simulator for another tenant’s devices', async () => {
    const { iii, calls } = engine({ 'ios-simulator': [], android: [device('Pixel_7')] })
    expect((await readDevices(iii, 'acme', WORKERS)).devices).toEqual([])
    expect(calls).toEqual([{ fn: 'ios-simulator::devices::list', tenant: 'acme' }])
  })
})

describe('a worker that comes, goes or fails', () => {
  it('keeps its devices while it fails, and lets them go when it is gone', async () => {
    const before = await readDevices(engine({ 'ios-simulator': [device('U1')] }).iii, 'default', WORKERS)
    const failing = await readDevices(engine({ 'ios-simulator': new Error('simctl') }).iii, 'default', WORKERS, before)
    expect(failing.devices.map((d) => d.udid)).toEqual(['U1'])
    expect(failing.problems).toHaveLength(1)
    expect((await readDevices(engine({}).iii, 'default', WORKERS, before)).devices).toEqual([])
  })

  it('is noticed when it arrives, also when it can’t list yet', async () => {
    expect(await anyArrived(engine({}).iii, ['android'])).toBe(false)
    expect(await anyArrived(engine({ android: [] }).iii, ['android'])).toBe(true)
    expect(await anyArrived(engine({ android: new Error('starting') }).iii, ['android'])).toBe(true)
  })

  it('a page asks only for the devices it shows', async () => {
    const { iii, calls } = engine({ 'ios-simulator': [device('U1')], android: [device('Pixel_7')] })
    expect((await readDevices(iii, 'default', ['android'])).devices.map((d) => d.udid)).toEqual(['Pixel_7'])
    expect(calls).toHaveLength(1)
  })
})

describe('names', () => {
  it('a key leads back to its device', () => {
    const key = deviceKey('android', 'default', 'Pixel_7.1')
    expect(parseDeviceKey(key)).toEqual({ worker: 'android', tenant: 'default', udid: 'Pixel_7.1' })
  })

  it('runtimes read as a person says them', () => {
    expect(runtimeLabel('com.apple.CoreSimulator.SimRuntime.iOS-26-5')).toBe('iOS 26.5')
    expect(runtimeLabel('android-35')).toBe('Android, API 35')
    expect(runtimeLabel('')).toBe('')
  })

  it('a start without room is told from one that failed', () => {
    const refusal = 'handler error: not enough room: it takes about 4.0 GiB of memory, and 1.8 GiB are free'
    expect(missingRoom(refusal)).toBe('it takes about 4.0 GiB of memory, and 1.8 GiB are free')
    expect(missingRoom('the emulator ended')).toBeNull()
  })

  it('a missing function is told from a failed one', () => {
    expect(isMissingFunction({ code: 'function_not_found' })).toBe(true)
    expect(isMissingFunction(new Error('no Android tools found'))).toBe(false)
  })
})
