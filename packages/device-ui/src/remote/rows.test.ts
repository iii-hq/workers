import { describe, expect, it, vi } from 'vitest'
import type { Listed, Model } from './api'

vi.mock('@iii-dev/console-ui', () => ({ StatusDot: () => null }))
const { byPlatform, modelKey, openKey, readRemoteKey, remoteRows } = await import('./rows')

const listed: Listed = {
  sources: [
    { id: 'mini', name: 'Mac mini', kind: 'ssh', max_devices: 2 },
    { id: 'cloud', name: 'Expo', kind: 'expo', max_devices: 2 },
  ],
  devices: [{ id: 'mini/iii-1', source: 'mini', there: 'U1', platform: 'ios', model: 'iPhone 17', version: '27.0' }],
  coming: [],
}
const models: Model[] = [
  { source: 'mini', id: 'U1', platform: 'ios', model: 'iPhone 17', version: '27.0', running: true },
  { source: 'mini', id: 'U2', platform: 'ios', model: 'iPhone 17', version: '26.4' },
  { source: 'mini', id: 'R5C', platform: 'android', model: 'Galaxy S26', version: '17', unavailable: 'Not from here' },
  { source: 'cloud', platform: 'android', model: 'Android (Expo Simulator)', version: 'Cloud' },
]

describe('devices of other computers in the list', () => {
  const rows = remoteRows(listed, models)

  it('names the source at each device, and lists an open one once', () => {
    expect(rows.running.map((r) => r.description)).toEqual(['Mac mini · iOS 27.0'])
    const idle = byPlatform(rows.idle).map(([label, of]) => [label, of.map((r) => r.description)])
    expect(idle).toEqual([
      ['iOS simulators', ['Mac mini · iOS 26.4']],
      ['Android emulators', ['Mac mini · Can’t be used yet · Android 17', 'Expo · Costs money · Android']],
      ['Real phones', []],
    ])
  })

  it('says which one is a real phone', () => {
    const phone = { source: 'mini', id: 'phone:R5CT10', platform: 'ios', model: 'iPhone 17', phone: true }
    const said = (more: Partial<Model>) => {
      const { idle } = remoteRows(listed, [{ ...phone, version: '26.1', ...more }])
      expect(byPlatform(idle).map(([, of]) => of.length)).toEqual([0, 0, 1])
      return idle[0].description
    }
    expect(said({ unavailable: 'It has to be allowed' })).toBe('Mac mini · Not allowed yet · iOS 26.1')
    expect(said({ allowed_since_ms: Date.now() })).toMatch(/^Mac mini · Allowed since \d.* · iOS 26\.1$/)
  })

  it('says that a machine is looked for, instead of losing its devices', () => {
    const lost = { ...listed, devices: [{ ...listed.devices[0], reconnecting: true }] }
    expect(remoteRows(lost, models).running[0].description).toBe('Mac mini · iOS 27.0 · Reconnecting')
  })

  it('keeps apart two devices with one name', () => {
    expect(new Set(models.map(modelKey)).size).toBe(models.length)
  })

  it('knows a device of another computer from one of this machine', () => {
    expect(readRemoteKey(openKey('mini/iii-1'))).toEqual({ kind: 'open', id: 'mini/iii-1' })
    expect(readRemoteKey(modelKey(models[0]))).toEqual({ kind: 'model' })
    for (const own of [null, 'ios-simulator/default/U1', 'U1']) expect(readRemoteKey(own)).toBeNull()
  })
})
