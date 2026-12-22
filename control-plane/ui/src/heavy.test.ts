import { describe, expect, it } from 'vitest'
import { heavyChip, stillHeavy } from './heavy'
import type { Heavy } from './types'

const heavy = (over: Partial<Heavy> = {}): Heavy => ({ activity_id: 'a', name: 'Program name', kind: 'process.outside', project_id: null, why: 'cpu', cpu_percent: 100, rss_bytes: 2 * 1024 ** 3, capabilities: ['stop'], ...over })

describe('something heavy, in the machine strip', () => {
  it('names the one thing, how much it uses and the way out', () => {
    expect(heavyChip([])).toBeNull()
    expect(heavyChip([heavy()])).toMatchObject({ title: 'Program name', amount: '1 core', stop: { activity_id: 'a' }, sort: 'cpu' })
    expect(heavyChip([heavy({ cpu_percent: 140 })])?.amount).toBe('1.4 cores')
    expect(heavyChip([heavy({ why: 'memory', cpu_percent: 3 })])).toMatchObject({ amount: '2.0 GiB', sort: 'memory' })
  })
  it('offers to show it when it cannot be stopped from here', () => {
    expect(heavyChip([heavy({ capabilities: [] })])?.stop).toBeNull()
  })
  it('counts several and adds up what they use', () => {
    const two = [heavy({ cpu_percent: 220 }), heavy({ activity_id: 'b', cpu_percent: 80 }), heavy({ activity_id: 'c', why: 'memory', cpu_percent: 5 })]
    expect(heavyChip(two)).toEqual({ title: '3 heavy', amount: '3 cores', stop: null, sort: 'cpu' })
  })
  it('drops what already ended', () => {
    expect(stillHeavy([heavy(), heavy({ activity_id: 'b' })], new Set(['a'])).map((h) => h.activity_id)).toEqual(['b'])
    expect(stillHeavy(undefined, new Set())).toEqual([])
  })
})
