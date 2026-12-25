import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { fetchResolved, fetchWork } from './api'
import { togetherOf } from './model'

describe('fetchWork (A16)', () => {
  it('asks for everything in one round trip', async () => {
    const asked: string[] = []
    const iii = {
      call: (id: string) => {
        asked.push(id)
        return new Promise(() => undefined)
      },
    } as unknown as ExtensionIii
    void fetchWork(iii)
    await Promise.resolve()
    expect(asked.sort()).toEqual([
      'control-plane::activities::list',
      'control-plane::activities::list',
      'control-plane::activities::list',
      'control-plane::attention::list',
      'control-plane::projects::list',
      'control-plane::status',
    ])
  })

  it('keeps works in the same folder apart from all that asks, and out of what was resolved (D-184)', async () => {
    const same = { id: 'control-plane:conflict:a|b|c', kind: 'conflict', activity_id: 'a', waits: false }
    const ask = { id: 'x', kind: 'approval', activity_id: 'a', waits: true }
    const iii = {
      call: async (id: string) => (id === 'control-plane::attention::list' ? { items: [same, ask], open_count: 1 } : { activities: [], projects: [] }),
    } as unknown as ExtensionIii
    const work = await fetchWork(iii)
    expect(work.attention).toEqual([ask])
    expect(work.openAttention).toBe(1)
    expect([...togetherOf(work.together)]).toEqual([['a', ['b', 'c']]])
    expect(await fetchResolved(iii)).toEqual([ask])
  })

  it('starts what was resolved with the last answer, however old its request is (R34)', async () => {
    const at = (id: string, resolved_at: number) => ({ id, kind: 'approval', activity_id: 'a', waits: true, resolved_at })
    const newer = Array.from({ length: 12 }, (_, i) => at(`n${i}`, 100 - i))
    const iii = { call: async () => ({ items: [...newer, at('bob', 200)] }) } as unknown as ExtensionIii
    const ids = (await fetchResolved(iii)).map((i) => i.id)
    expect(ids).toHaveLength(12)
    expect(ids[0]).toBe('bob')
  })
})
