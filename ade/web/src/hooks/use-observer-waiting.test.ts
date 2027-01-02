// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'
import { listWaitingSessions } from '@/lib/backend/observers'
import type { Conversation } from '@/types/chat'
import {
  useConversationsWithWaiting,
  waitingCopies,
  withObserverWaiting,
} from './use-observer-waiting'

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

  it('gives a chat that waits the same copy while it and its mark are', () => {
    const held = chat('held')
    const waiting = new Map([['held', { observers: 1, labels: [] }]])
    const copies = waitingCopies()
    const pass = () =>
      withObserverWaiting([held, chat('streams')], waiting, copies)
    expect(pass()[0]).toBe(pass()[0])
  })

  it('keeps the copies of two lists side by side apart', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const held = chat('held')
    // Each list reads marks of its own.
    const marks = [1, 2].map(
      () => new Map([['held', { observers: 1, labels: [] }]]),
    )
    const rows: Conversation[][] = [[], []]
    const List = (props: { at: number; chats: Conversation[] }) => {
      rows[props.at].push(
        useConversationsWithWaiting(props.chats, marks[props.at])[0],
      )
      return null
    }
    const root = createRoot(document.createElement('div'))
    const draw = () => {
      const chats = [held, chat('streams')]
      const lists = [0, 1].map((at) =>
        createElement(List, { key: at, at, chats }),
      )
      act(() => root.render(createElement('div', null, lists)))
    }
    draw()
    draw()
    for (const seen of rows) expect(new Set(seen).size).toBe(1)
    act(() => root.unmount())
    vi.unstubAllGlobals()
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
