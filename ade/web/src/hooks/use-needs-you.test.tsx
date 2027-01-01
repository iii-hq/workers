// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { archiveHolds } from '@/lib/archive-hold'
import { chatStance } from '@/lib/chat-row-activity'
import { asleepChats } from '@/lib/chat-snooze'
import type { ChatNeed, Conversation } from '@/types/chat'
import {
  useConversationsWithNeeds,
  useNeedsYou,
  withNeedsYou,
} from './use-needs-you'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

afterEach(() => vi.unstubAllGlobals())

describe('withNeedsYou', () => {
  it('joins needs on, drops settled ones, and keeps untouched rows', () => {
    const plain = chat('plain')
    const out = withNeedsYou(
      [plain, chat('settled', { needsYou: 'input' }), chat('held')],
      new Map([['held', 'approval']]),
    )
    expect(out[0]).toBe(plain)
    expect(out[1]).not.toHaveProperty('needsYou')
    expect(out[2].needsYou).toBe('approval')
  })

  it('gives a chat that waits the same copy while it and its need are', () => {
    const [held, settled] = [chat('held'), chat('old', { needsYou: 'input' })]
    const pass = (need: ChatNeed) =>
      withNeedsYou([held, settled, chat('streams')], new Map([['held', need]]))
    const [first, second, other] = [
      pass('input'),
      pass('input'),
      pass('approval'),
    ]
    expect(second[0]).toBe(first[0])
    expect(second[1]).toBe(first[1])
    expect(other[0].needsYou).toBe('approval')
  })

  it('joins since when, and draws a row again only when that changed', () => {
    const list = [chat('held')]
    const pass = (since: number) =>
      withNeedsYou(
        list,
        Object.assign(new Map([['held', 'input' as const]]), {
          since: new Map([['held', since]]),
        }),
      )[0]
    expect(pass(7).needsYouSince).toBe(7)
    expect(pass(7)).toBe(pass(7))
    expect(pass(8).needsYouSince).toBe(8)
    expect(withNeedsYou([pass(8)], new Map())[0]).not.toHaveProperty(
      'needsYouSince',
    )
  })

  it('keeps a side chat’s form on the main chat until it closes', () => {
    const main = chat('main', { status: 'done', snoozed: { at: 10 } })
    const side = chat('side', { sessionMetadata: { side_chat_of: 'main' } })
    const needs = (since: number) =>
      Object.assign(new Map([['side', 'form' as const]]), {
        since: new Map([['side', since]]),
      })
    const list = [main, side]
    const open = withNeedsYou(list, needs(11))
    expect(open[0].needsYou).toBe('form')
    expect(chatStance(open[0])).toBe('asks')
    expect(archiveHolds(open).get('main')).toBe('asks')
    expect(asleepChats(open, 20).has('main')).toBe(false)
    expect(asleepChats(withNeedsYou(list, needs(9)), 20).has('main')).toBe(true)
    // The archive supplies the side chats separately.
    expect(withNeedsYou([main], needs(11), [side])[0].needsYou).toBe('form')
    const closed = withNeedsYou(open, new Map())
    expect(chatStance(closed[0])).toBe('rest')
    expect(archiveHolds(closed).size).toBe(0)
  })

  it('returns the same list when nothing changed', () => {
    const list = [chat('a'), chat('b')]
    expect(withNeedsYou(list, new Map())).toBe(list)
  })
})

describe('useConversationsWithNeeds', () => {
  it('reads once for the whole list, and again when the doorbell rings', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const answers: Map<string, ChatNeed>[] = [
      new Map([['c3', 'approval']]),
      new Map(),
    ]
    let ring = () => {}
    const off = vi.fn()
    const backend = {
      listNeedsYou: vi.fn(async () => answers.shift() ?? new Map()),
      onNeedsYouChanged: vi.fn((onEvent: () => void) => {
        ring = onEvent
        return off
      }),
    }
    const list = Array.from({ length: 50 }, (_, i) => chat(`c${i}`))
    let shown: Conversation[] = []
    function List() {
      shown = useConversationsWithNeeds(list, useNeedsYou(backend, true))
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<List />))
    expect(backend.listNeedsYou).toHaveBeenCalledTimes(1)
    expect(backend.onNeedsYouChanged).toHaveBeenCalledTimes(1)
    expect(shown.filter((c) => c.needsYou).map((c) => c.id)).toEqual(['c3'])

    await act(async () => ring())
    expect(backend.listNeedsYou).toHaveBeenCalledTimes(2)
    expect(shown.some((c) => c.needsYou)).toBe(false)

    await act(async () => root.unmount())
    expect(off).toHaveBeenCalledTimes(1)
  })

  it('tries a failed read again, but not where there is no index', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.useFakeTimers()
    const held: ChatNeed = 'approval'
    const listNeedsYou = vi
      .fn<() => Promise<Map<string, ChatNeed>>>()
      .mockRejectedValueOnce(new Error('timed out'))
      .mockResolvedValue(new Map([['c1', held]]))
    let shown: Conversation[] = []
    const list = [chat('c1')]
    function List(props: { read: typeof listNeedsYou }) {
      shown = useConversationsWithNeeds(
        list,
        useNeedsYou(
          { listNeedsYou: props.read, onNeedsYouChanged: undefined },
          true,
        ),
      )
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<List read={listNeedsYou} />))
    expect(shown[0].needsYou).toBeUndefined()
    await act(async () => vi.advanceTimersByTimeAsync(2_000))
    expect(shown[0].needsYou).toBe('approval')

    const missing = vi
      .fn<() => Promise<Map<string, ChatNeed>>>()
      .mockRejectedValue(
        Object.assign(new Error('no'), { code: 'function_not_found' }),
      )
    await act(async () => root.render(<List read={missing} />))
    await act(async () => vi.advanceTimersByTimeAsync(300_000))
    expect(missing).toHaveBeenCalledTimes(1)
    await act(async () => root.unmount())
    vi.useRealTimers()
  })

  it('reads no more once the list is gone, also when a read fails late', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.useFakeTimers()
    let fail = (_error: Error) => {}
    const listNeedsYou = vi.fn(
      () =>
        new Promise<Map<string, ChatNeed>>((_resolve, reject) => {
          fail = reject
        }),
    )
    const backend = { listNeedsYou, onNeedsYouChanged: undefined }
    const list = [chat('c1')]
    function List() {
      useConversationsWithNeeds(list, useNeedsYou(backend, true))
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<List />))
    await act(async () => root.unmount())
    fail(new Error('timed out'))
    await vi.advanceTimersByTimeAsync(300_000)
    expect(listNeedsYou).toHaveBeenCalledTimes(1)
    vi.useRealTimers()
  })
})
