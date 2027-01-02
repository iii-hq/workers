import { expect, describe as group, it } from 'vitest'
import { describe, finished, missing, newSource, sourcesOf, withoutSource, withSource } from './settings'

const settings = {
  machines: [{ id: 'mini', name: 'Mac mini', target: 'me@mini' }],
  pools: [{ id: 'pool', name: 'Pool', url: 'https://pool.example.com', token: 'secret://X' }],
}

group('the sources in the settings', () => {
  it('lists every kind, and changes only the one that is meant', () => {
    expect(sourcesOf(settings).map((s) => [s.kind, s.entry.id])).toEqual([
      ['ssh', 'mini'],
      ['simlock', 'pool'],
    ])
    const moved = withSource(settings, 'ssh', { ...settings.machines[0], target: 'me@other' }, settings.machines[0])
    expect(moved).toEqual({ ...settings, machines: [{ id: 'mini', name: 'Mac mini', target: 'me@other' }] })
    expect(withoutSource(settings, sourcesOf(settings)[0])).toEqual({ ...settings, machines: [] })
    expect(sourcesOf(null)).toEqual([])
  })

  it('doesn’t bring back one that was removed meanwhile', () => {
    expect(withSource({ machines: [] }, 'ssh', settings.machines[0], settings.machines[0])).toBeNull()
  })

  it('names a new one for good, with a secret of its own', () => {
    const entry = finished('expo', { ...newSource('expo'), project: ' p1 ', idle_minutes: 5 }, settings)
    expect(entry).toEqual({
      id: 'expo-simulators',
      name: 'Expo Simulators',
      project: 'p1',
      idle_minutes: 5,
      token: 'secret://DEVICES_EXPO_SIMULATORS',
    })
    // Renamed, it stays the one it was. An empty field goes back to its default.
    expect(finished('ssh', { id: 'mini', name: 'Mac', target: 'x', identity_file: '' }, settings)).toEqual({
      id: 'mini',
      name: 'Mac',
      target: 'x',
    })
    expect(finished('ssh', { name: 'Pool', target: 'x' }, settings).id).toBe('pool-2')
  })

  it('says what is missing', () => {
    expect(missing('ssh', { name: 'A', target: '-oProxyCommand=x' })).toMatch(/alias/)
    expect(missing('ssh', { name: 'A', target: 'a b' })).toMatch(/alias/)
    expect(missing('ssh', { name: 'A', target: 'me@host' })).toBeNull()
    expect(missing('simlock', { name: 'A', url: 'x' })).toMatch(/address/)
    expect(missing('expo', { name: 'A', project: 'p', max_minutes: 10 })).toMatch(/Idle/)
    expect(missing('expo', { name: ' ' })).toMatch(/name/)
  })

  it('wants a day to allow at least one session', () => {
    const expo = { name: 'Expo', project: 'p1' }
    expect(missing('expo', expo)).toBeNull()
    expect(missing('expo', { ...expo, max_minutes: 100 })).toContain('up to 1000 cents')
    expect(missing('expo', { ...expo, max_minutes: 100, max_cents_per_day: 1000 })).toBeNull()
  })

  it('tells where each is and what it may take', () => {
    expect(describe('ssh', settings.machines[0])).toBe('me@mini')
    expect(describe('simlock', settings.pools[0])).toBe('pool.example.com · Up to 1 device at once, 120 min each')
    expect(describe('expo', {})).toBe('Up to 2 sessions at once, each stopped after 30 min or 10 idle min')
  })
})
