import { describe, expect, it } from 'vitest'
import { listWaitingSessions } from '@/lib/backend/observers'
import type { Conversation } from '@/types/chat'
import { withObserverWaiting } from './use-observer-waiting'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

describe('withObserverWaiting', () => {
  it('joins marks on, drops stale ones, and keeps untouched rows', () => {
    const plain = chat('plain')
    const stale = chat('stale', { waitingOn: { observers: 1, labels: [] } })
    const fresh = { observers: 2, labels: ['x'] }
    const out = withObserverWaiting(
      [plain, stale, chat('fresh')],
      new Map([['fresh', fresh]]),
    )
    expect(out[0]).toBe(plain)
    expect(out[1]).not.toHaveProperty('waitingOn')
    expect(out[2].waitingOn).toBe(fresh)
  })

  it('returns the same list when nothing changed', () => {
    const list = [chat('a'), chat('b')]
    expect(withObserverWaiting(list, new Map())).toBe(list)
  })
})

describe('listWaitingSessions', () => {
  it('reads harness::observers::waiting into a map, skipping bad rows', async () => {
    const calls: unknown[] = []
    const client = {
      call: async (fn: string, args: unknown) => {
        calls.push([fn, args])
        return {
          sessions: [
            { session_id: 's1', observers: 2, labels: ['a', 7, ''] },
            { session_id: 's2', observers: 1 },
            { session_id: 's3', observers: 0 },
            { observers: 4 },
          ],
        }
      },
    } as unknown as Parameters<typeof listWaitingSessions>[0]
    const waiting = await listWaitingSessions(client)
    expect(calls).toEqual([['harness::observers::waiting', {}]])
    expect([...waiting]).toEqual([
      ['s1', { observers: 2, labels: ['a'] }],
      ['s2', { observers: 1, labels: [] }],
    ])
  })
})
