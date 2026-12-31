import { describe, expect, it } from 'vitest'
import {
  byteSize,
  isNearlyFull,
  loadOf,
  usedShare,
  withSample,
} from '../src/machine-load'

const snapshot = {
  cpu: { usage: 34.2, threads: 16 },
  memory: { total: 64e9, used: 48e9, available: 16e9 },
  volumes: [
    { mount: '/', fs: 'ext4', total: 1e12, used: 700e9, available: 200e9 },
    { mount: '/data', fs: 'xfs', total: 2e12, used: 1e12, available: 1e12 },
  ],
}

describe('machine load', () => {
  it('reads a snapshot, and nothing from what is none', () => {
    const load = loadOf(snapshot)
    expect(load).toMatchObject({ cpu: 34.2, threads: 16 })
    expect(load?.memory).toEqual({ used: 48e9, total: 64e9 })
    expect(load?.volumes.map(usedShare)).toEqual([78, 50])
    expect(loadOf(null)).toBeNull()
    expect(loadOf({})).toBeNull()
    expect(loadOf({ cpu: { usage: null } })).toEqual({
      cpu: null,
      threads: 0,
      memory: null,
      volumes: [],
    })
  })

  it('takes a sample in and keeps what it leaves out', () => {
    const load = loadOf(snapshot)
    if (!load) throw new Error('no load')
    const next = withSample(load, {
      at: 1,
      values: { cpu: 90, ram: 50, 'space:/': 99.9 },
      volumes: [
        { mount: '/', fs: 'ext4', total: 1e12, used: 899e9, available: 1e9 },
      ],
    })
    expect(next.cpu).toBe(90)
    expect(next.memory).toEqual({ used: 32e9, total: 64e9 })
    expect(next.volumes).toEqual([{ mount: '/', used: 899e9, available: 1e9 }])
    expect(withSample(load, { at: 1, values: {} })).toEqual(load)
    expect(withSample(load, null)).toEqual(load)
  })

  it('counts a disk as nearly full by what is left, small ones by their share', () => {
    const volume = (used: number, available: number) => ({
      mount: '/',
      used,
      available,
    })
    expect(isNearlyFull(volume(990e9, 10e9))).toBe(false)
    expect(isNearlyFull(volume(996e9, 4e9))).toBe(true)
    expect(isNearlyFull(volume(18e9, 2e9))).toBe(false)
    expect(isNearlyFull(volume(19.5e9, 0.5e9))).toBe(true)
  })

  it('writes sizes in decimal units', () => {
    expect([0, 999, 2.1e9, 48e9, 1.5e12].map(byteSize)).toEqual([
      '0 B',
      '999 B',
      '2.1 GB',
      '48 GB',
      '1.5 TB',
    ])
  })
})
