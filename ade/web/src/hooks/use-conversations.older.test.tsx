// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient, type IIIConnectionState } from '@/lib/iii-client'
import type { SessionDirectoryHandlers } from '@/lib/sessions/events'
import { type ConversationsApi, useConversations } from './use-conversations'

const events = vi.hoisted(() => ({
  handlers: undefined as SessionDirectoryHandlers | undefined,
}))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: (_: unknown, handlers: never) => {
    events.handlers = handlers
    return () => {}
  },
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let root: Root
let connection: (state: IIIConnectionState) => void
/** The engine's sessions, newest first; a page holds two. */
let engine: string[]
let onOlderPage: () => Promise<void>
const unreadable = new Set<string>()
let metadata: Record<string, Record<string, unknown>>

const meta = (id: string) => ({
  session_id: id,
  title: id,
  description: '',
  status: 'done',
  metadata: metadata[id] ?? {},
  created_at: 1,
  updated_at: 100 - Number(id.slice(1)),
  message_count: 1,
})

const call = vi.fn(async (fn: string, input: Record<string, unknown>) => {
  if (fn === 'session::get' && unreadable.has(input.session_id as string))
    throw new Error('offline')
  if (fn === 'session::get')
    return engine.includes(input.session_id as string)
      ? { meta: meta(input.session_id as string) }
      : null
  if (fn !== 'session::list') return null
  // The runs beside them.
  if (!(input.kinds as string[]).includes('user'))
    return { sessions: [], next_cursor: null }
  const from = Number(input.cursor ?? 0)
  const sessions = engine.slice(from, from + 2).map(meta)
  const end = from + 2 < engine.length ? String(from + 2) : null
  if (input.cursor) await onOlderPage()
  return { sessions, next_cursor: end }
})

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}

const ids = () => api.conversations.filter((c) => !c.draft).map((c) => c.id)
const loadOlder = () => act(async () => api.olderConversations.load())

const readById = (...sessions: string[]) =>
  act(async () => api.olderConversations.read(sessions))
const reads = () =>
  call.mock.calls
    .filter(([fn]) => fn === 'session::get')
    .map(([, input]) => input.session_id)

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  unreadable.clear()
  engine = ['c1', 'c2', 'c3', 'c4', 'c5']
  onOlderPage = async () => {}
  metadata = {}
  vi.mocked(getIiiClient).mockResolvedValue({
    call,
    addConnectionStateListener: (listener: typeof connection) => {
      connection = listener
      listener('connected')
      return () => {}
    },
  } as never)
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})

afterEach(async () => {
  await act(async () => root.unmount())
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

it('opens on one page and reads the older ones when asked', async () => {
  expect(ids()).toEqual(['c1', 'c2'])
  expect(api.olderConversations.hasMore).toBe(true)
  await loadOlder()
  expect(ids()).toEqual(['c1', 'c2', 'c3', 'c4'])
  await loadOlder()
  expect(ids()).toEqual(['c1', 'c2', 'c3', 'c4', 'c5'])
  expect(api.olderConversations).toMatchObject({
    hasMore: false,
    loading: false,
  })
})

it('reads one page at a time', async () => {
  await act(async () => {
    api.olderConversations.load()
    api.olderConversations.load()
  })
  expect(ids()).toEqual(['c1', 'c2', 'c3', 'c4'])
  expect(call.mock.calls.filter(([, input]) => input.cursor)).toHaveLength(1)
})

it('shows a chat of an older page again that was unarchived while offline', async () => {
  await loadOlder()
  const archived = (at?: number) => ({
    session_id: 'c4',
    title: 'c4',
    metadata: at ? { archived_at: at } : {},
    timestamp: 200,
  })
  await act(async () =>
    events.handlers?.onMetaUpdated?.(archived(150) as never),
  )
  expect(ids()).not.toContain('c4')
  await act(async () => connection('disconnected'))
  // Its own check fails, as when more was read than a reconnect checks.
  unreadable.add('c4')
  await act(async () => connection('connected'))
  expect(ids()).not.toContain('c4')
  await loadOlder()
  expect(ids()).toContain('c4')
})

const archive = (id: string, at: number | null, timestamp: number) =>
  act(async () =>
    events.handlers?.onMetaUpdated?.({
      session_id: id,
      title: id,
      metadata: at === null ? {} : { archived_at: at },
      timestamp,
    } as never),
  )

it('reads a pinned chat again after an unarchive, if it is still missing', async () => {
  unreadable.add('c5')
  await readById('c5')
  expect(ids()).toEqual(['c1', 'c2'])
  unreadable.clear()
  await archive('c2', 150, 200)
  await archive('c2', null, 300)
  await readById('c5')
  expect(ids()).toEqual(['c1', 'c2', 'c5'])
})

it('starts over after an unarchive, and skips nothing that moved up', async () => {
  expect(ids()).toEqual(['c1', 'c2'])
  await archive('c1', 150, 200)
  // One chat less above: the top page now ends a chat further down.
  engine = ['c2', 'c3', 'c4', 'c5']
  await archive('c2', 250, 300)
  await archive('c2', null, 400)
  expect(ids()).toEqual(['c2', 'c3'])
  await loadOlder()
  expect(ids()).toEqual(['c2', 'c3', 'c4', 'c5'])
})

it('keeps a page on its way when only an overtaken answer comes in', async () => {
  const answers: Array<() => void> = []
  const hold = (sessions: string[], next_cursor: string) =>
    call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answers.push(() =>
            resolve({ sessions: sessions.map(meta), next_cursor } as never),
          )
        }),
    )
  hold(['c1', 'c2'], '2')
  await archive('c2', 150, 200)
  await archive('c2', null, 300)
  hold(['c1', 'c2'], '2')
  await archive('c2', 350, 400)
  await archive('c2', null, 500)
  expect(answers).toHaveLength(2)
  await act(async () => answers[1]())
  hold(['c3', 'c4'], '4')
  await loadOlder()
  await act(async () => answers[0]())
  expect(api.olderConversations.loading).toBe(true)
  await act(async () => answers[2]())
  expect(ids()).toEqual(['c1', 'c2', 'c3', 'c4'])
  await loadOlder()
  expect(ids()).toEqual(['c1', 'c2', 'c3', 'c4', 'c5'])
})

it('says a page failed, and reads it when asked again', async () => {
  onOlderPage = async () => {
    throw new Error('offline')
  }
  await loadOlder()
  expect(api.olderConversations).toMatchObject({
    hasMore: true,
    loading: false,
    failed: true,
  })
  onOlderPage = async () => {}
  await loadOlder()
  expect(ids()).toEqual(['c1', 'c2', 'c3', 'c4'])
  expect(api.olderConversations.failed).toBe(false)
})

it('does not bring back a chat deleted while its page was on its way', async () => {
  onOlderPage = async () => {
    events.handlers?.onDeleted?.({ session_id: 'c3' } as never)
  }
  await loadOlder()
  expect(ids()).toEqual(['c1', 'c2', 'c4'])
})

it('keeps what was read through a reconnect, newest first', async () => {
  await loadOlder()
  engine = ['c0', ...engine]
  await act(async () => connection('disconnected'))
  await act(async () => connection('connected'))
  // The list starts over, so nothing that moved meanwhile is skipped.
  expect(ids()).toEqual(['c0', 'c1', 'c2', 'c3', 'c4'])
  expect(api.olderConversations.hasMore).toBe(true)
  await loadOlder()
  await loadOlder()
  expect([...ids()].sort()).toEqual(['c0', 'c1', 'c2', 'c3', 'c4', 'c5'])
  expect(api.olderConversations.hasMore).toBe(false)
})

it('a page asked for before a reconnect neither counts nor blocks', async () => {
  let release = () => {}
  onOlderPage = () => new Promise((resolve) => (release = resolve))
  await loadOlder()
  expect(api.olderConversations.loading).toBe(true)
  await act(async () => connection('disconnected'))
  await act(async () => connection('connected'))
  expect(api.olderConversations.loading).toBe(false)
  await act(async () => release())
  expect(ids()).toEqual(['c1', 'c2'])
  onOlderPage = async () => {}
  await loadOlder()
  expect(ids()).toEqual(['c1', 'c2', 'c3', 'c4'])
})

it('reads single chats past the end, each once, behind the newer ones', async () => {
  await readById('c5')
  await readById('c5', 'c4')
  expect(reads()).toEqual(['c5', 'c4'])
  expect(ids()).toEqual(['c1', 'c2', 'c4', 'c5'])
  // The list still goes on where its page ended.
  expect(api.olderConversations.hasMore).toBe(true)
  await loadOlder()
  expect([...ids()].sort()).toEqual(['c1', 'c2', 'c3', 'c4', 'c5'])
})

it('leaves out a single chat that is gone, archived or a sub-agent', async () => {
  metadata = {
    c3: { archived_at: 5 },
    c4: { parent_session_id: 'c5' },
    c5: { side_chat_of: 'c1' },
  }
  await readById('c3', 'c4', 'c5', 'c9')
  expect(ids()).toEqual(['c1', 'c2'])
})

it('shows a side chat that was kept, unless its conversation is archived', async () => {
  const kept = (of: string) => ({ side_chat_of: of, side_chat_keep: true })
  engine = [...engine, 'c6']
  metadata = { c4: kept('c1'), c5: kept('c6'), c6: { archived_at: 5 } }
  await readById('c4', 'c5')
  expect(ids()).toEqual(['c1', 'c2', 'c4'])
})

it('does not show a kept side chat while its conversation cannot be read', async () => {
  engine = [...engine, 'c6']
  metadata = {
    c5: { side_chat_of: 'c6', side_chat_keep: true },
    c6: { archived_at: 5 },
  }
  unreadable.add('c6')
  await readById('c5')
  expect(ids()).toEqual(['c1', 'c2'])
})

it('tries a single chat again after a failure, and not on every render', async () => {
  vi.useFakeTimers()
  try {
    call.mockImplementationOnce(async () => {
      throw new Error('offline')
    })
    await readById('c4')
    await readById('c4')
    expect(reads()).toEqual(['c4'])
    expect(ids()).toEqual(['c1', 'c2'])
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000)
    })
    expect(ids()).toEqual(['c1', 'c2', 'c4'])
  } finally {
    vi.useRealTimers()
  }
})

describe('a chat that could not be read', () => {
  const pass = (ms: number) =>
    act(async () => {
      await vi.advanceTimersByTimeAsync(ms)
    })
  const unread = () => api.olderConversations.unread
  const warn = vi.spyOn(console, 'warn')
  beforeEach(async () => {
    vi.useFakeTimers()
    warn.mockImplementation(() => {})
    unreadable.add('c5')
    await readById('c5')
    await pass(61_000)
    expect(unread()).toEqual([])
    await pass(1_000)
    expect(unread()).toEqual(['c5'])
    expect(warn).toHaveBeenCalledTimes(1)
  })
  afterEach(() => {
    warn.mockReset()
    vi.useRealTimers()
  })

  it('is read again when asked, and only then', async () => {
    // A page without it doesn't forget it, and nobody asks again by themselves.
    await act(async () => api.olderConversations.load())
    await readById('c5')
    expect(reads()).toHaveLength(6)
    expect(unread()).toEqual(['c5'])

    let answer = () => {}
    call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          answer = () => resolve({ meta: meta('c5') })
        }),
    )
    await act(async () => api.olderConversations.readUnread())
    await act(async () => api.olderConversations.readUnread())
    expect(reads()).toHaveLength(7)
    expect(api.olderConversations.readingUnread).toBe(true)
    expect(unread()).toEqual(['c5'])
    await act(async () => answer())
    expect(api.olderConversations.readingUnread).toBe(false)
    expect(unread()).toEqual([])
    expect(ids()).toContain('c5')
  })

  it('stays missing when that fails too, and can be asked for once more', async () => {
    await act(async () => api.olderConversations.readUnread())
    await pass(62_000)
    expect(reads()).toHaveLength(12)
    expect(api.olderConversations.readingUnread).toBe(false)
    expect(unread()).toEqual(['c5'])
    await act(async () => api.olderConversations.readUnread())
    expect(reads()).toHaveLength(13)
  })

  it('is not missed once it is deleted', async () => {
    await act(async () =>
      events.handlers?.onDeleted?.({ session_id: 'c5' } as never),
    )
    expect(unread()).toEqual([])
  })

  it('is not missed once it is archived', async () => {
    await act(async () =>
      events.handlers?.onMetaUpdated?.({
        session_id: 'c5',
        title: 'c5',
        timestamp: 200,
        metadata: { archived_at: 200 },
      } as never),
    )
    expect(unread()).toEqual([])
  })

  it('is not missed when it is deleted while it is read again', async () => {
    await act(async () => api.olderConversations.readUnread())
    await act(async () =>
      events.handlers?.onDeleted?.({ session_id: 'c5' } as never),
    )
    await pass(62_000)
    expect(reads()).toHaveLength(12)
    expect(unread()).toEqual([])
    expect(api.olderConversations.readingUnread).toBe(false)
  })

  it('is not missed once a page brings it', async () => {
    await act(async () => api.olderConversations.load())
    await act(async () => api.olderConversations.load())
    expect(ids()).toContain('c5')
    expect(unread()).toEqual([])
  })

  it('is forgotten when the list starts over', async () => {
    await act(async () => connection('disconnected'))
    await act(async () => connection('connected'))
    expect(unread()).toEqual([])
  })
})

it('drops a single chat read before a reconnect: it may be gone since', async () => {
  let answer = () => {}
  call.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answer = () => resolve({ meta: meta('c4') })
      }),
  )
  await readById('c4')
  await act(async () => connection('disconnected'))
  engine = engine.filter((id) => id !== 'c4')
  await act(async () => connection('connected'))
  await act(async () => answer())
  expect(ids()).toEqual(['c1', 'c2'])
})
