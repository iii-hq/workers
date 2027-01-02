// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import type { ChatGroup } from '@/lib/chat-groups'
import { getIiiClient } from '@/lib/iii-client'
import { tellListFailure } from '@/lib/list-failure'
import {
  assignChatGroup,
  deleteChatGroup,
  getSession,
  listChatGroups,
  listGroupedSessions,
  listSessions,
  saveChatGroup,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  listGroupedSessions: vi.fn(),
  listChatGroups: vi.fn(),
  saveChatGroup: vi.fn(),
  assignChatGroup: vi.fn(),
  deleteChatGroup: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(async () => ({ items: [], hasMore: false })),
}))
vi.mock('@/lib/list-failure', () => ({
  tellListFailure: vi.fn(),
  tellStayed: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

const red: ChatGroup = { id: 'g1', name: 'Red', position: 0, revision: 1 }
let api: ConversationsApi
let root: Root

const session = (id: string, chat_group?: ChatGroup): SessionMeta => ({
  session_id: id,
  title: id,
  description: '',
  status: 'done',
  metadata: chat_group ? { chat_group } : {},
  created_at: 1,
  updated_at: 1,
  message_count: 2,
})
/** Each list that was worked out, by its identity. */
const lists = new Set<unknown>()
function Probe() {
  api = useConversations(undefined, false, true)
  lists.add(api.conversations)
  return null
}
async function boot(chatGroups = true) {
  setChatCapabilitiesForTests({
    ...NO_CHAT_CAPABILITIES,
    loaded: true,
    chatGroups,
  })
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => {})
}
const groupOf = (id: string) =>
  api.conversations.find((c) => c.id === id)?.chatGroup
const directory = () =>
  vi.mocked(subscribeSessionDirectory).mock.calls.at(-1)?.[1]
const event = (
  id: string,
  group: ChatGroup | undefined,
  timestamp: number,
) => ({
  session_id: id,
  title: id,
  description: '',
  metadata: group ? { chat_group: group } : {},
  timestamp,
})
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))
const heard = (id: string, group: ChatGroup | undefined, timestamp: number) =>
  act(async () => {
    directory()?.onMetaUpdated?.(event(id, group, timestamp))
    // Events are taken together, a moment later.
    await wait(40)
  })
let connect: (state: string) => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: typeof connect) => {
      connect = listener
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([
    session('a', red),
    session('b', red),
    session('c'),
  ])
  vi.mocked(listGroupedSessions).mockResolvedValue({
    sessions: [session('a', red), session('b', red), session('far', red)],
    complete: true,
  })
  vi.mocked(listChatGroups).mockResolvedValue([
    { ...red, session_ids: ['a', 'b', 'far'] },
  ])
  vi.mocked(getSession).mockImplementation(async (id) => session(id))
  vi.mocked(assignChatGroup).mockResolvedValue({ moved: [], missing: [] })
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

describe('the groups the engine keeps', () => {
  it('hold chats past the end of the list, and follow every device', async () => {
    await boot()
    expect(groupOf('far')).toEqual(red)
    expect(groupOf('c')).toBeUndefined()
    await heard('c', red, 10)
    expect(groupOf('c')).toEqual(red)
    await heard('c', undefined, 20)
    expect(groupOf('c')).toBeUndefined()
  })

  it('change for all members in one call, on what the person saw', async () => {
    await boot()
    let answer = (_: { group: ChatGroup; missing: string[] }) => {}
    vi.mocked(saveChatGroup).mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    const next = { ...red, name: 'Ruby', color: 'rose' }
    await act(async () => void api.grouping.save(next, [], red))
    expect(['a', 'b', 'far'].map((id) => groupOf(id)?.name)).toEqual([
      'Ruby',
      'Ruby',
      'Ruby',
    ])
    const saved = { ...next, revision: 2 }
    await act(async () => answer({ group: saved, missing: [] }))
    expect(vi.mocked(saveChatGroup).mock.calls).toEqual([
      [
        {
          group_id: 'g1',
          name: 'Ruby',
          color: 'rose',
          position: 0,
          revision: 1,
          session_ids: [],
        },
      ],
    ])
    expect(groupOf('far')).toEqual(saved)
  })

  it('show what is there when another device was first', async () => {
    await boot()
    const conflict = { code: 'session/conflict', message: 'read it again' }
    vi.mocked(saveChatGroup).mockRejectedValue(conflict)
    const theirs = { ...red, name: 'Theirs', revision: 2 }
    vi.mocked(listChatGroups).mockResolvedValue([
      { ...theirs, session_ids: ['a', 'b', 'far'] },
    ])
    let result: unknown
    await act(async () => {
      result = await api.grouping.save({ ...red, name: 'Mine' }, [], red)
    })
    expect(result).toEqual({ error: conflict })
    expect(groupOf('a')).toEqual(theirs)
    expect(groupOf('far')).toEqual(theirs)
    // One read says it of all of them.
    expect(getSession).not.toHaveBeenCalled()
  })

  it('hand on a refusal also when no chat at hand is in the group', async () => {
    await boot()
    const conflict = { code: 'session/conflict', message: 'at revision 0' }
    vi.mocked(saveChatGroup).mockRejectedValue(conflict)
    const gone = { ...red, id: 'gone' }
    let result: unknown
    await act(async () => {
      result = await api.grouping.save(gone, [], gone)
    })
    expect(result).toEqual({ error: conflict })
  })

  it('say who was taken out when ending one failed halfway', async () => {
    await boot()
    vi.mocked(deleteChatGroup).mockRejectedValue(new Error('offline'))
    vi.mocked(listChatGroups).mockResolvedValue([
      { ...red, session_ids: ['b', 'far'] },
    ])
    let result: { error?: unknown; members?: string[] } = {}
    await act(async () => {
      result = await api.grouping.remove(red)
    })
    expect(result.error).toBeInstanceOf(Error)
    expect(result.members).toEqual(['a'])
    expect(groupOf('b')).toEqual(red)
  })

  it('go back when a move is refused', async () => {
    await boot()
    vi.mocked(assignChatGroup).mockRejectedValue(new Error('offline'))
    let result: { error?: unknown } = {}
    await act(async () => {
      result = await api.grouping.assign(['c'], red)
    })
    expect(result.error).toBeInstanceOf(Error)
    expect(groupOf('c')).toBeUndefined()
  })

  it('end for every member, also those this page never saw', async () => {
    await boot()
    vi.mocked(deleteChatGroup).mockResolvedValue({
      group: red,
      session_ids: ['a', 'b', 'far', 'archived'],
    })
    let members: string[] = []
    await act(async () => {
      members = (await api.grouping.remove(red)).members
    })
    expect(members).toEqual(['a', 'b', 'far', 'archived'])
    expect(groupOf('a')).toBeUndefined()
  })

  it('take one change of a big group as one, and read no chat for it', async () => {
    const ids = Array.from({ length: 100 }, (_, i) => `m${i}`)
    vi.mocked(listSessions).mockResolvedValue(ids.map((id) => session(id, red)))
    await boot()
    vi.mocked(getSession).mockClear()
    lists.clear()
    const next = { ...red, name: 'Ruby', revision: 2 }
    // Each event comes by itself, as over a socket.
    for (const id of ids)
      await act(async () => directory()?.onMetaUpdated?.(event(id, next, 10)))
    // Longer than the time of a chat is read back after.
    await act(async () => wait(700))
    expect(ids.every((id) => groupOf(id)?.name === 'Ruby')).toBe(true)
    expect(getSession).not.toHaveBeenCalled()
    expect(lists.size).toBeLessThanOrEqual(3)
    // Its name changed: that does move its time.
    await act(async () => {
      directory()?.onMetaUpdated?.({ ...event('m1', red, 20), title: 'new' })
      await wait(700)
    })
    expect(vi.mocked(getSession).mock.calls).toEqual([['m1']])
  })

  it('ask in batches about chats that left while nobody listened', async () => {
    const ids = Array.from({ length: 120 }, (_, i) => `z${i + 100}`)
    const members = ids.map((id) => session(id, red))
    vi.mocked(listGroupedSessions).mockResolvedValue({
      sessions: members,
      complete: true,
    })
    vi.mocked(listSessions).mockResolvedValue([])
    await boot()
    expect(groupOf('z100')).toEqual(red)
    vi.useFakeTimers()
    try {
      let answer = (_: { sessions: SessionMeta[]; complete: boolean }) => {}
      vi.mocked(listGroupedSessions).mockReturnValue(
        new Promise((resolve) => {
          answer = resolve
        }),
      )
      await act(async () => connect('reconnecting'))
      await act(async () => connect('connected'))
      await act(async () => vi.advanceTimersByTimeAsync(0))
      // The store has gone through a batch of its own by now.
      vi.mocked(getSession).mockClear()
      await act(async () => answer({ sessions: [], complete: true }))
      expect(vi.mocked(getSession).mock.calls.length).toBeLessThanOrEqual(50)
      await act(async () => vi.advanceTimersByTimeAsync(10_000))
      expect(ids.filter((id) => groupOf(id))).toEqual([])
    } finally {
      vi.useRealTimers()
    }
  })

  it('do not ask about a chat they heard of during the read', async () => {
    await boot()
    let answer = (_: { sessions: SessionMeta[]; complete: boolean }) => {}
    vi.mocked(listGroupedSessions).mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    // Past the end of the list, so nobody else asks about it either.
    vi.mocked(listSessions).mockResolvedValue([session('a', red), session('b')])
    await act(async () => connect('reconnecting'))
    await act(async () => connect('connected'))
    await act(async () => {})
    await heard('b', red, 50)
    vi.mocked(getSession).mockClear()
    await act(async () =>
      answer({
        sessions: [session('a', red), session('far', red)],
        complete: true,
      }),
    )
    expect(getSession).not.toHaveBeenCalled()
    expect(groupOf('b')).toEqual(red)
  })

  it('are nowhere on an engine without them', async () => {
    await boot(false)
    expect(listGroupedSessions).not.toHaveBeenCalled()
    expect(api.grouping.available).toBe(false)
    expect(api.conversations.every((c) => !('chatGroup' in c))).toBe(true)
  })
})

describe('a new chat in a group', () => {
  const sent = (id: string) =>
    act(async () =>
      directory()?.onCreated?.({
        session_id: id,
        title: id,
        status: 'idle',
        created_at: 5,
      } as never),
    )

  it('joins once its session is there, and only once', async () => {
    await boot()
    let id = ''
    await act(async () => {
      id = api.createNew()
      api.draftGroups.set(id, red)
    })
    expect(assignChatGroup).not.toHaveBeenCalled()
    expect(api.draftGroups.of.get(id)).toEqual(red)
    await sent(id)
    expect(assignChatGroup).toHaveBeenCalledExactlyOnceWith([id], 'g1')
    expect(groupOf(id)).toEqual(red)
    expect(api.draftGroups.of.size).toBe(0)
  })

  it('is sent without one when the group ended before, and says so', async () => {
    await boot()
    vi.mocked(assignChatGroup).mockRejectedValue({
      code: 'session/not_found',
      message: 'g1',
    })
    vi.mocked(listChatGroups).mockResolvedValue([])
    let id = ''
    await act(async () => {
      id = api.createNew()
      api.draftGroups.set(id, red)
    })
    await sent(id)
    expect(tellListFailure).toHaveBeenCalledExactlyOnceWith(
      'The new chat is in no group: “Red” ended before it was sent.',
    )
    expect(groupOf(id)).toBeUndefined()
  })

  it('is a chat without one when "New chat" takes the blank one', async () => {
    await boot()
    let id = ''
    await act(async () => {
      id = api.createNew()
      api.draftGroups.set(id, red)
    })
    await act(async () => {
      expect(api.createNew()).toBe(id)
    })
    await sent(id)
    expect(assignChatGroup).not.toHaveBeenCalled()
  })
})
