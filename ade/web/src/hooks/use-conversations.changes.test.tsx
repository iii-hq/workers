// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient, type IIIConnectionState } from '@/lib/iii-client'
import type { SessionDirectoryHandlers } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import {
  type ConversationsApi,
  changedRowsToTake,
  useConversations,
} from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
const events = vi.hoisted(() => ({
  handlers: undefined as SessionDirectoryHandlers | undefined,
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: (_: unknown, handlers: never) => {
    events.handlers = handlers
    return () => {}
  },
  subscribeSessionTranscript: () => () => {},
}))

/** A session-manager that numbers its changes; a page of its list holds two. */
let sessions: Map<string, SessionMeta>
let log: string[]
let process: string
let older: boolean
const unreadable = new Set<string>()
/** What a read of the list waits for, when set. */
let listWaits: (() => Promise<void>) | undefined

function change(id: string, patch: Partial<SessionMeta> | null) {
  const before = sessions.get(id)
  if (patch === null) sessions.delete(id)
  else
    sessions.set(id, {
      session_id: id,
      title: id,
      description: '',
      status: 'done',
      metadata: {},
      created_at: Date.now() + 1_000,
      updated_at: 1,
      message_count: 1,
      ...before,
      ...patch,
    })
  log.push(id)
}

const cursor = () => `${process}.${log.length}`
const call = vi.fn(async (fn: string, input: Record<string, unknown>) => {
  if (fn === 'session::get') {
    const id = input.session_id as string
    if (unreadable.has(id)) throw new Error('offline')
    const meta = sessions.get(id)
    return meta ? { meta } : null
  }
  if (fn === 'session::changes') {
    if (older) throw new Error('function_not_found')
    const [from, at] = String(input.since).split('.')
    if (from !== process)
      return { cursor: cursor(), reset: true, sessions: [], deleted: [] }
    const ids = [...new Set(log.slice(Number(at)))]
    return {
      cursor: cursor(),
      reset: false,
      sessions: ids.flatMap((id) => sessions.get(id) ?? []),
      deleted: ids.filter((id) => !sessions.has(id)),
    }
  }
  if (fn === 'session::messages-tail') return { messages: [], has_more: false }
  if (fn !== 'session::list') return null
  const from = Number(input.cursor ?? 0)
  const all = [...sessions.values()]
    .filter(({ metadata }) => {
      const parent = sessions.get(String(metadata?.parent_session_id))
      return !metadata?.archived_at && !parent?.metadata?.archived_at
    })
    .sort((a, b) => b.updated_at - a.updated_at)
  await listWaits?.()
  return {
    sessions: all.slice(from, from + 2),
    next_cursor: from + 2 < all.length ? String(from + 2) : null,
    ...(input.include_changes_cursor && !older
      ? { changes_cursor: cursor() }
      : {}),
  }
})
const asked = () => call.mock.calls.map(([fn]) => fn)

let api: ConversationsApi
let root: Root
let connection: (state: IIIConnectionState) => void
function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
const shown = () =>
  api.conversations
    .filter((c) => !c.draft)
    .map((c) => c.id)
    .sort()
const titleOf = (id: string) =>
  api.conversations.find((c) => c.id === id)?.title

/** The connection breaks, `meanwhile` happens, and it is back. */
async function away(meanwhile: () => void = () => {}) {
  await act(async () => connection('disconnected'))
  meanwhile()
  call.mockClear()
  await act(async () => connection('connected'))
}

async function open() {
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  localStorage.clear()
  unreadable.clear()
  listWaits = undefined
  sessions = new Map()
  log = []
  process = 'p1'
  older = false
  for (const n of [1, 2, 3, 4, 5])
    change(`c${n}`, { updated_at: 100 - n, created_at: 1 })
  vi.mocked(getIiiClient).mockResolvedValue({
    call,
    addConnectionStateListener: (listener: typeof connection) => {
      connection = listener
      listener('connected')
      return () => {}
    },
  } as never)
  await open()
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.clearAllMocks()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('back after a lost connection', () => {
  it('hears that nothing changed, and reads no list or messages', async () => {
    await act(async () => api.olderConversations.load())
    await act(async () => void api.watchConversation('c1'))
    await away()
    // The second is for the draft in the open chat (`useDraftAfterBreak`).
    expect(asked()).toEqual(['session::changes', 'session::get'])
    expect(shown()).toEqual(['c1', 'c2', 'c3', 'c4'])
    expect(api.conversationsLoading).toBe(false)
    expect(api.olderConversations.hasMore).toBe(true)
    expect(api.conversations.find((c) => c.id === 'c1')?.hydrated).toBe(true)
    // The pages go on where they were.
    await act(async () => api.olderConversations.load())
    expect(shown()).toEqual(['c1', 'c2', 'c3', 'c4', 'c5'])
  })

  it('leaves every chat the same object when nothing changed', async () => {
    await away()
    const before = api.conversations
    await away()
    expect(api.conversations.length).toBe(before.length)
    for (const [i, conversation] of api.conversations.entries())
      expect(conversation).toBe(before[i])
  })

  it('takes a new title, a new chat and a deleted one', async () => {
    await away(() => {
      change('c2', { title: 'Renamed' })
      change('c9', { updated_at: 200 })
      change('c1', null)
    })
    expect(asked()).toEqual(['session::changes', 'session::get'])
    expect(shown()).toEqual(['c2', 'c9'])
    expect(titleOf('c2')).toBe('Renamed')
    await away()
    expect(asked()).toEqual(['session::changes'])
  })

  it('reads the open chat again only when it changed', async () => {
    await act(async () => void api.watchConversation('c1'))
    await away(() => change('c2', { title: 'Another' }))
    expect(asked()).not.toContain('session::messages-tail')
    await away(() => change('c1', { message_count: 2 }))
    expect(
      asked().filter((fn) => fn === 'session::messages-tail'),
    ).toHaveLength(1)
  })

  it('leaves an old chat to its page, and changes it once it is there', async () => {
    await away(() => change('c5', { title: 'Old one' }))
    expect(shown()).toEqual(['c1', 'c2'])
    await act(async () => api.olderConversations.load())
    await act(async () => api.olderConversations.load())
    expect(titleOf('c5')).toBe('Old one')
    // Every page is read now: nothing would bring this one later.
    await away(() => change('c0', { updated_at: 0 }))
    expect(shown()).toContain('c0')
  })

  it('hides a chat archived meanwhile, and shows it again', async () => {
    await away(() => change('c2', { metadata: { archived_at: 5 } }))
    expect(shown()).toEqual(['c1'])
    await away(() => change('c2', { metadata: {} }))
    expect(shown()).toContain('c2')
  })

  // A pin and a move to a project leave the chat's own date alone.
  it.each(['with numbers', 'without'])(
    'takes a change that did not move the date, %s',
    async (kind) => {
      if (kind === 'without') {
        await act(async () => root.unmount())
        older = true
        await open()
      }
      const project = (id: string) => ({ project_id: id })
      change('c1', { metadata: project('one') })
      await act(async () =>
        events.handlers?.onMetaUpdated?.({
          session_id: 'c1',
          title: 'c1',
          description: '',
          metadata: project('one'),
          timestamp: 5_000,
        }),
      )
      const c1 = () => api.conversations.find((c) => c.id === 'c1')
      expect(c1()?.sessionMetadata).toMatchObject(project('one'))
      await away(() => change('c1', { metadata: project('two') }))
      expect(c1()?.sessionMetadata).toMatchObject(project('two'))
    },
  )

  it('reads the parent of a sub-agent when neither side has it', async () => {
    await away(() =>
      change('child', {
        updated_at: 300,
        metadata: { spawned_by: 'agent', parent_session_id: 'c5' },
      }),
    )
    expect(shown()).toEqual(['c1', 'c2', 'c5', 'child'])
  })

  it('brings an old chat unarchived meanwhile with its sub-agents', async () => {
    await act(async () => root.unmount())
    // Younger than every chat on show, and past the end of the list.
    change('old', {
      created_at: 300,
      updated_at: 50,
      metadata: { archived_at: 5 },
    })
    change('its-agent', {
      updated_at: 499,
      metadata: { spawned_by: 'agent', parent_session_id: 'old' },
    })
    await open()
    expect(shown()).toEqual(['c1', 'c2'])
    // The write names the chat alone.
    await away(() => change('old', { metadata: {} }))
    expect(shown()).toContain('its-agent')
  })

  it('reads an open chat whose own read went down with the connection', async () => {
    call.mockImplementationOnce(() => new Promise(() => {}))
    await act(async () => void api.watchConversation('c5'))
    expect(shown()).not.toContain('c5')
    await away()
    expect(asked()).not.toContain('session::list')
    expect(shown()).toContain('c5')
  })

  it.each([
    // One made during the break: a known one would make the list be read again.
    ['c9', 'deleted'],
    ['c2', 'archived'],
  ])(
    'keeps %s %s when that happened while the answer was on its way',
    async (id, how) => {
      let answer = () => {}
      await act(async () => connection('disconnected'))
      change(id, { title: 'Renamed', updated_at: 200 })
      const before = { ...sessions.get(id) } as SessionMeta
      const at = cursor()
      call.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            answer = () =>
              resolve({
                cursor: at,
                reset: false,
                sessions: [before],
                deleted: [],
              })
          }),
      )
      await act(async () => connection('connected'))
      const event = { session_id: id, timestamp: 5_000 }
      await act(async () => {
        if (how === 'deleted') events.handlers?.onDeleted?.(event)
        else
          events.handlers?.onMetaUpdated?.({
            ...event,
            title: 'Renamed',
            description: '',
            metadata: { archived_at: 5 },
          })
      })
      await act(async () => answer())
      expect(shown()).toContain('c1')
      expect(shown()).not.toContain(id)
    },
  )

  it('reads everything anew when the engine cannot tell, once', async () => {
    await away(() => {
      process = 'p2'
      log = []
      change('c1', { title: 'After the restart' })
    })
    expect(asked().slice(0, 2)).toEqual(['session::changes', 'session::list'])
    expect(titleOf('c1')).toBe('After the restart')
    await away()
    expect(asked()).toEqual(['session::changes'])
  })

  it('asks from the old point again when something could not be taken in', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    unreadable.add('c1')
    await away(() => {
      change('c1', null)
      change('c2', { title: 'Renamed' })
    })
    const since = call.mock.calls[0][1].since
    expect(shown()).toEqual(['c1', 'c2'])
    unreadable.clear()
    await away()
    expect(call.mock.calls[0]).toEqual([
      'session::changes',
      { since, limit: 200 },
      { timeoutMs: 10_000 },
    ])
    expect(shown()).toEqual(['c2'])
  })

  it('goes on with the held chats a full list left out, and asks for changes meanwhile', async () => {
    for (let n = 6; n <= 60; n++) change(`c${n}`, { updated_at: 100 - n })
    await act(async () => root.unmount())
    await open()
    while (api.olderConversations.hasMore)
      await act(async () => api.olderConversations.load())
    expect(shown()).toHaveLength(60)
    const reads = () => asked().filter((fn) => fn === 'session::get').length

    await away(() => {
      process = 'p2'
      log = []
    })
    // The list brings two; 50 of the other 58 are read one by one.
    expect([asked()[1], reads()]).toEqual(['session::list', 50])
    // No list, no single reads either: the server doesn't answer.
    listWaits = () => Promise.reject(new Error('offline'))
    await away(() => {
      process = 'p3'
      log = []
    })
    expect([asked()[1], reads()]).toEqual(['session::list', 0])
    listWaits = undefined
    await away()
    expect([asked()[0], reads()]).toEqual(['session::list', 50])
    await away()
    expect([asked()[0], reads()]).toEqual(['session::changes', 8])
    expect(asked()).not.toContain('session::list')
    await away()
    expect(asked()).toEqual(['session::changes'])
  })

  it('asks again for a page that went down with the connection', async () => {
    let answer = () => {}
    listWaits = () =>
      new Promise((resolve) => {
        answer = resolve
      })
    await act(async () => api.olderConversations.load())
    expect(api.olderConversations.loading).toBe(true)
    await away()
    expect(api.olderConversations).toMatchObject({
      hasMore: true,
      loading: false,
      failed: false,
    })
    const late = answer
    listWaits = undefined
    await act(async () => api.olderConversations.load())
    await act(async () => api.olderConversations.load())
    expect(shown()).toEqual(['c1', 'c2', 'c3', 'c4', 'c5'])
    // The first answer comes after all: it neither ends nor turns back a thing.
    await act(async () => late())
    expect(shown()).toEqual(['c1', 'c2', 'c3', 'c4', 'c5'])
    expect(api.olderConversations).toMatchObject({
      hasMore: false,
      loading: false,
    })
  })

  it('does not count as read while the tree of an unarchived chat is missing', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await away(() => change('c2', { metadata: { archived_at: 5 } }))
    listWaits = () => Promise.reject(new Error('offline'))
    await away(() => change('c2', { metadata: {} }))
    const since = call.mock.calls[0][1].since
    await act(async () => vi.advanceTimersByTimeAsync(1_000))
    listWaits = undefined
    await away()
    expect(call.mock.calls[0][1].since).toBe(since)
  })

  it('does not count as read while the chat above a new one could not be read', async () => {
    // It may be archived, and then nothing under it is to be seen. The list
    // ends before it, and it didn't change.
    change('above', { created_at: 1 })
    log.pop()
    unreadable.add('above')
    await away(() =>
      change('new', {
        updated_at: 200,
        metadata: { spawned_by: 'agent', parent_session_id: 'above' },
      }),
    )
    const since = call.mock.calls[0][1].since
    unreadable.clear()
    await away()
    expect(call.mock.calls[0][1].since).toBe(since)
    await away()
    expect(call.mock.calls[0][1].since).not.toBe(since)
  })

  it('looks up again past a chat that shows only because one above it could not be read', async () => {
    // Neither is in the list, and only the two below them have changed.
    change('top', { created_at: 1, metadata: { archived_at: 5 } })
    log.pop()
    unreadable.add('top')
    const under = (parent_session_id: string) => ({
      updated_at: 200,
      metadata: { spawned_by: 'agent', parent_session_id },
    })
    await away(() => {
      change('middle', under('top'))
      change('new', under('middle'))
    })
    const since = call.mock.calls[0][1].since
    expect(shown()).toEqual(expect.arrayContaining(['middle', 'new']))
    // The next return can't read it either.
    await away()
    expect(call.mock.calls[0][1].since).toBe(since)
    unreadable.clear()
    await away()
    expect(call.mock.calls[0][1].since).toBe(since)
    expect(shown()).not.toContain('middle')
    expect(shown()).not.toContain('new')
    await away()
    expect(call.mock.calls[0][1].since).not.toBe(since)
  })

  it('does not take a chat that was opened by its id for proof of what is above it', async () => {
    change('top', { created_at: 1, metadata: { archived_at: 5 } })
    change('middle', {
      created_at: 1,
      metadata: { spawned_by: 'agent', parent_session_id: 'top' },
    })
    log.splice(-2)
    unreadable.add('top')
    await act(async () => void api.watchConversation('middle'))
    expect(shown()).toContain('middle')
    // Only the one under it changes: the opened one is not asked for again.
    await away(() =>
      change('new', {
        updated_at: 200,
        metadata: { spawned_by: 'agent', parent_session_id: 'middle' },
      }),
    )
    const since = call.mock.calls[0][1].since
    unreadable.clear()
    await away()
    expect(call.mock.calls[0][1].since).toBe(since)
    expect(shown()).not.toContain('new')
  })

  it('keeps the messages of a chat that is read while another is read again', async () => {
    await act(async () => void api.watchConversation('c1'))
    const answerAs = call.getMockImplementation()
    if (!answerAs) throw new Error('nobody answers')
    let answer = () => {}
    call.mockImplementation(async (fn, input) => {
      if (fn === 'session::messages-tail' && input.session_id === 'c2')
        await new Promise<void>((resolve) => (answer = resolve))
      return answerAs(fn, input)
    })
    await act(async () => connection('disconnected'))
    change('c1', { updated_at: 500 })
    await act(async () => void api.watchConversation('c2'))
    await act(async () => connection('connected'))
    await act(async () => answer())
    const isRead = (id: string) =>
      api.conversations.find((c) => c.id === id)?.hydrated
    expect([isRead('c1'), isRead('c2')]).toEqual([true, true])
    call.mockImplementation(answerAs)
  })

  it('compares the draft of a chat that opens while the list could not be read', async () => {
    listWaits = () => Promise.reject(new Error('offline'))
    await away(() => {
      process = 'p2'
      // Written on another device meanwhile.
      change('c1', { draft: 'buy seeds' })
    })
    expect(asked()).toContain('session::list')
    expect(api.getDraftText('c1')).toBeUndefined()
    await act(async () => void api.watchConversation('c1'))
    expect(api.getDraftText('c1')).toBe('buy seeds')
  })

  it('reads the parent of many new sub-agents once at most', async () => {
    const agents = (parent: string) => {
      for (let n = 0; n < 20; n++)
        change(`${parent}-${n}`, {
          updated_at: 300 + n,
          metadata: { spawned_by: 'agent', parent_session_id: parent },
        })
    }
    await away(() => {
      change('new', { updated_at: 400 })
      agents('new')
    })
    expect(asked()).toEqual(['session::changes'])
    expect(shown()).toHaveLength(23)
    await away(() => agents('c5'))
    const reads = call.mock.calls.filter(([fn]) => fn === 'session::get')
    // Once up the chain of its children, once to show it.
    expect(reads.map(([, input]) => input.session_id)).toEqual(['c5', 'c5'])
  })

  it('lists everything when a person asks for it', async () => {
    call.mockClear()
    await act(async () => api.retryConversations())
    expect(asked()).toContain('session::list')
    expect(asked()).not.toContain('session::changes')
  })

  it('lists everything with a session-manager that numbers nothing', async () => {
    await act(async () => root.unmount())
    older = true
    await open()
    await away(() => change('c2', { title: 'Renamed' }))
    expect(asked()[0]).toBe('session::list')
    expect(asked()).not.toContain('session::changes')
    expect(titleOf('c2')).toBe('Renamed')
  })

  it('asks again for a chat whose own read had failed', async () => {
    const before = api.olderConversations
    unreadable.add('c4')
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await act(async () => api.olderConversations.read(['c4']))
    unreadable.clear()
    await away()
    // Whoever asks for chats, the sidebar, sees a new object and asks again.
    expect(api.olderConversations).not.toBe(before)
    await act(async () => api.olderConversations.read(['c4']))
    expect(shown()).toContain('c4')
  })

  it('misses no chat any more after a break, also one it was reading again', async () => {
    unreadable.add('c4')
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await act(async () => api.olderConversations.read(['c4']))
    await act(async () => void (await vi.advanceTimersByTimeAsync(62_000)))
    expect(api.olderConversations.unread).toEqual(['c4'])
    await act(async () => api.olderConversations.readUnread())
    expect(api.olderConversations.readingUnread).toBe(true)

    unreadable.clear()
    await away()
    expect(asked()).not.toContain('session::list')
    expect(api.olderConversations).toMatchObject({
      unread: [],
      readingUnread: false,
    })
    await act(async () => api.olderConversations.read(['c4']))
    expect(shown()).toContain('c4')
  })
})

describe('changedRowsToTake', () => {
  const row = (id: string, metadata = {}) =>
    ({ session_id: id, metadata }) as SessionMeta
  it('takes the known, the listed and the archived, with their parents', () => {
    const rows = [
      row('known'),
      row('listed', { side_chat_of: 'parent' }),
      row('archived', { archived_at: 1 }),
      row('parent', { parent_session_id: 'grandparent' }),
      row('old'),
    ]
    const { take, read } = changedRowsToTake(rows, {
      known: new Set(['known']),
      listed: ({ session_id }) => session_id === 'listed',
    })
    expect(take.map(({ session_id }) => session_id)).toEqual([
      'known',
      'listed',
      'parent',
      'archived',
    ])
    expect(read).toEqual(['grandparent'])
  })
})
