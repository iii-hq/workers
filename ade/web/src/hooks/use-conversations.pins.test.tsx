// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { type ChatPin, inPinOrder, pinAt } from '@/lib/chat-pins'
import { getIiiClient } from '@/lib/iii-client'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import {
  loadPinnedConversationIds,
  savePinnedConversationIds,
  usePinnedConversations,
} from '@/lib/pinned-conversations'
import {
  getSession,
  listPinnedSessions,
  listSessions,
  pinSession,
  unpinSession,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  listPinnedSessions: vi.fn(),
  pinSession: vi.fn(),
  unpinSession: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(async () => ({ items: [], hasMore: false })),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let list: ReturnType<typeof usePinnedConversations>
let failure: string | null
let root: Root
/** The engine: which chats there are, and their pins. */
let chats: string[]
let pins: Map<string, ChatPin>
let archived: Set<string>

const session = (id: string): SessionMeta => ({
  session_id: id,
  title: id,
  description: '',
  status: 'done',
  metadata: {
    ...(pins.has(id) ? { pinned: pins.get(id) } : {}),
    ...(archived.has(id) ? { archived_at: 5 } : {}),
  },
  created_at: 1,
  updated_at: 1,
  message_count: 2,
})
const inEngine = () => inPinOrder(pins).map(([id]) => id)

function Probe() {
  api = useConversations(undefined, false, true)
  list = usePinnedConversations(api.pinning)
  failure = useListFailure()
  return null
}
const settle = async () => {
  for (let i = 0; i < 12; i++) await act(async () => {})
}
async function boot(can: object = { pins: true, archive: true }) {
  setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, loaded: true, ...can })
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await settle()
}
/** The event of a change that is in the engine already. */
const heard = (id: string, timestamp: number) =>
  act(async () => {
    const { title, description, metadata } = session(id)
    vi.mocked(subscribeSessionDirectory)
      .mock.calls.at(-1)?.[1]
      .onMetaUpdated?.({
        session_id: id,
        title,
        description,
        metadata,
        timestamp,
      })
    await new Promise((resolve) => setTimeout(resolve, 40))
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  tellListFailure(null)
  chats = ['a', 'b', 'c', 'd']
  pins = new Map()
  archived = new Set()
  vi.mocked(getIiiClient).mockResolvedValue({
    call: async () => null,
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  const open = () => chats.filter((id) => !archived.has(id))
  vi.mocked(listSessions).mockImplementation(async () => open().map(session))
  vi.mocked(listPinnedSessions).mockImplementation(async () => ({
    sessions: open()
      .filter((id) => pins.has(id))
      .map(session),
    complete: true,
  }))
  vi.mocked(getSession).mockImplementation(async (id) =>
    chats.includes(id) ? session(id) : null,
  )
  vi.mocked(pinSession).mockImplementation(async (id, place) => {
    if (!chats.includes(id)) throw new Error('no such session')
    pins.set(id, pinAt(id, place, pins, 10))
    return session(id)
  })
  vi.mocked(unpinSession).mockImplementation(async (id) => {
    pins.delete(id)
    return session(id)
  })
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

describe('pins the engine keeps', () => {
  it('shows a pin at the click, on top, and moves it beside another', async () => {
    await boot()
    await act(async () => void list.togglePin('b'))
    await act(async () => void list.togglePin('a'))
    expect(list.pinnedIds).toEqual(['a', 'b'])
    let answer = (_: SessionMeta) => {}
    vi.mocked(pinSession).mockReturnValueOnce(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    await act(async () => void list.movePin('a', 'b', 'after'))
    expect(list.pinnedIds).toEqual(['b', 'a'])
    expect(pinSession).toHaveBeenLastCalledWith('a', { below: 'b' })
    pins.set('a', pinAt('a', { below: 'b' }, pins, 10))
    await act(async () => answer(session('a')))
    expect(list.pinnedIds).toEqual(['b', 'a'])
    // Nothing of it is this browser's own.
    expect(loadPinnedConversationIds()).toEqual([])
  })

  it('takes it back when the engine refuses, and says why', async () => {
    await boot()
    vi.mocked(pinSession).mockRejectedValueOnce(new Error('no room'))
    let stands: boolean | undefined
    await act(async () => {
      stands = await list.togglePin('a')
    })
    expect(stands).toBe(false)
    expect(list.pinnedIds).toEqual([])
    expect(failure).toBe('The chat was not pinned: no room')
  })

  it('follows what another device did', async () => {
    pins.set('b', { at: 1, position: 0 })
    await boot()
    expect(list.pinnedIds).toEqual(['b'])
    pins.set('c', { at: 2, position: -1 })
    await heard('c', 20)
    expect(list.pinnedIds).toEqual(['c', 'b'])
    pins.delete('b')
    await heard('b', 21)
    expect(list.pinnedIds).toEqual(['c'])
  })

  it('puts an unpinned chat back in its old place', async () => {
    for (const [position, id] of ['a', 'b', 'c'].entries())
      pins.set(id, { at: 1, position })
    await boot()
    await act(async () => void list.setPin('b', null))
    expect(inEngine()).toEqual(['a', 'c'])
    await act(async () => void list.setPin('b', 1))
    expect(list.pinnedIds).toEqual(['a', 'b', 'c'])
    await act(async () => void list.setPin('a', null))
    await act(async () => void list.setPin('a', 0))
    expect(inEngine()).toEqual(['a', 'b', 'c'])
  })

  it('keeps an archived chat off the list, and its pin for later', async () => {
    pins.set('a', { at: 1, position: 0 })
    pins.set('b', { at: 1, position: 1 })
    await boot()
    archived.add('a')
    await heard('a', 20)
    expect(list.pinnedIds).toEqual(['b'])
    archived.delete('a')
    await heard('a', 21)
    expect(list.pinnedIds).toEqual(['a', 'b'])
    expect(unpinSession).not.toHaveBeenCalled()
  })
})

describe('the pins this browser kept before', () => {
  it('go to the engine in their order, below those that are there', async () => {
    pins.set('d', { at: 1, position: 3 })
    savePinnedConversationIds(['c', 'a', 'd'])
    await boot()
    expect(inEngine()).toEqual(['d', 'c', 'a'])
    expect(list.pinnedIds).toEqual(['d', 'c', 'a'])
    expect(pinSession).toHaveBeenCalledTimes(2)
    expect(loadPinnedConversationIds()).toEqual([])
  })

  it('stay here and in sight until they have arrived', async () => {
    savePinnedConversationIds(['a', 'b'])
    vi.mocked(pinSession).mockRejectedValueOnce(new Error('offline'))
    await boot()
    expect(inEngine()).toEqual(['b'])
    expect(list.pinnedIds).toEqual(['b', 'a'])
    expect(loadPinnedConversationIds()).toEqual(['a'])
    expect(failure).toBeNull()
    await act(async () => root.unmount())
    await boot()
    expect(inEngine()).toEqual(['b', 'a'])
    expect(loadPinnedConversationIds()).toEqual([])
  })

  it('stay when the engine could not even be read', async () => {
    savePinnedConversationIds(['a', 'b'])
    vi.mocked(listPinnedSessions).mockRejectedValue(new Error('offline'))
    await boot()
    expect(pinSession).not.toHaveBeenCalled()
    expect(list.pinnedIds).toEqual(['a', 'b'])
    expect(loadPinnedConversationIds()).toEqual(['a', 'b'])
  })

  it('are let go only for a chat that is gone', async () => {
    savePinnedConversationIds(['gone', 'a'])
    await boot()
    expect(inEngine()).toEqual(['a'])
    expect(loadPinnedConversationIds()).toEqual([])
  })

  it('do not come back when one is unpinned on its way', async () => {
    savePinnedConversationIds(['a', 'b'])
    let answer = () => {}
    vi.mocked(pinSession).mockImplementationOnce(
      (id, place) =>
        new Promise((resolve) => {
          answer = () => {
            pins.set(id, pinAt(id, place, pins, 10))
            resolve(session(id))
          }
        }),
    )
    await boot()
    await act(async () => void list.togglePin('a'))
    await act(async () => void list.togglePin('b'))
    expect(list.pinnedIds).toEqual([])
    await act(async () => answer())
    await settle()
    expect(inEngine()).toEqual([])
    expect(list.pinnedIds).toEqual([])
    expect(loadPinnedConversationIds()).toEqual([])
  })

  it('are all there is on an engine that keeps none', async () => {
    savePinnedConversationIds(['a'])
    await boot({ archive: true })
    await act(async () => void list.togglePin('b'))
    expect(list.pinnedIds).toEqual(['b', 'a'])
    expect(loadPinnedConversationIds()).toEqual(['b', 'a'])
    expect(listPinnedSessions).not.toHaveBeenCalled()
    expect(pinSession).not.toHaveBeenCalled()
  })
})
