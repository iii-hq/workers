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

  it('keeps what was there of a part that does not answer, and only of that part (D-227)', async () => {
    const ask = { id: 'x', kind: 'question', activity_id: 'a', waits: true }
    const row = (id: string, observed_state: string, provider = 'harness') => ({ id, kind: 'agent.session', provider, observed_state })
    const lists: Record<string, unknown[]> = {
      active: [row('a', 'running'), row('web', 'running', 'containers')],
      terminal: [row('done', 'completed')],
      all: [row('web', 'running', 'containers'), row('db', 'stopped', 'containers')],
    }
    const down = new Set<string>()
    const iii = {
      call: async (id: string, input: { filter?: { state?: string } }) => {
        const list = input.filter?.state ?? ''
        if (down.has(id) || down.has(list)) throw new Error('no answer')
        if (id === 'control-plane::attention::list') return { items: [ask], open_count: 1 }
        if (id === 'control-plane::projects::list') return { projects: [{ id: 'p' }] }
        return { activities: lists[list] ?? [] }
      },
    } as unknown as ExtensionIii
    const before = await fetchWork(iii)
    for (const part of ['control-plane::attention::list', 'control-plane::projects::list', 'terminal', 'all']) down.add(part)
    lists.active = [row('b', 'running')]
    const after = await fetchWork(iii, before)
    expect(after.attention).toEqual([ask])
    expect(after.openAttention).toBe(1)
    expect(after.projects).toEqual(before.projects)
    expect(after.completed.map((a) => a.id)).toEqual(['done'])
    // What answered counts: neither the agent that ended nor the container that is not running any more stays.
    expect(after.active.map((a) => a.id)).toEqual(['b', 'db'])
    // An answer that says nothing is open takes it away.
    down.clear()
    const none = { call: async () => ({ items: [], open_count: 0, activities: [], projects: [] }) } as unknown as ExtensionIii
    expect((await fetchWork(none, after)).attention).toEqual([])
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
