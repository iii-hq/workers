// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import {
  getSession,
  listSessions,
  markSessionRead,
  markSessionUnread,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  markSessionRead: vi.fn(),
  markSessionUnread: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(async () => ({ items: [], hasMore: false })),
}))
vi.mock('@/lib/completion-bell', async (original) => ({
  ...(await original<typeof import('@/lib/completion-bell')>()),
  ringForCompletionEvent: vi.fn(async () => {}),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let root: Root

const session = (
  read_at?: number,
  over: Partial<SessionMeta> = {},
): SessionMeta => ({
  session_id: 'a',
  title: 'a',
  description: '',
  status: 'done',
  status_since: 100,
  metadata: read_at === undefined ? {} : { read_at },
  created_at: 1,
  updated_at: 100,
  message_count: 2,
  ...over,
})
function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
async function boot(first: SessionMeta) {
  vi.mocked(listSessions).mockResolvedValue([first])
  vi.mocked(getSession).mockResolvedValue(first)
  await act(async () => root.render(<Probe />))
  await act(async () => {})
}
/** Not the first chat: a blank one stands before it. */
const changedAt = () =>
  api.conversations.find((c) => c.id === 'a')?.statusChangedAt
const events = () =>
  vi.mocked(subscribeSessionDirectory).mock.calls.at(-1)?.[1] ?? {}
const settled = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(500)
  })

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.mocked(getIiiClient).mockResolvedValue({
    browserId: 'browser',
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
    call: vi.fn(async () => ({})),
    on: vi.fn(() => () => {}),
    observe: vi.fn(() => () => {}),
  } as never)
  setChatCapabilitiesForTests({ readMarks: true })
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatCapabilitiesForTests(null)
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.clearAllMocks()
  localStorage.clear()
})

it('has the mark of the list, and of another device', async () => {
  await boot(session(99))
  expect(api.reading.available).toBe(true)
  expect(api.reading.readAt('a')).toBe(99)
  act(() =>
    events().onMetaUpdated?.({
      session_id: 'a',
      title: 'a',
      description: '',
      metadata: { read_at: 100 },
      timestamp: 120,
    }),
  )
  await settled()
  expect(api.reading.readAt('a')).toBe(100)
})

// Prevents: the green check of another time while session-manager restarts.
it('holds what it knows while the engine has no such function', async () => {
  await boot(session(99))
  act(() => setChatCapabilitiesForTests({}))
  expect(api.reading.available).toBe(true)
  expect(api.reading.readAt('a')).toBe(99)
})

// Prevents: a chat from before the update, marked unread on another device,
// showing as read here.
it('asks when a chat got its time with the mark of another device', async () => {
  await boot(session(undefined, { status_since: undefined }))
  vi.mocked(getSession).mockResolvedValue(session(99))
  act(() =>
    events().onMetaUpdated?.({
      session_id: 'a',
      title: 'a',
      description: '',
      metadata: { read_at: 99 },
      timestamp: 120,
    }),
  )
  await settled()
  expect(changedAt()).toBe(100)
})

// Prevents: a chat's first result showing as read until the next list read.
it('takes the first mark from the event the turn ended with', async () => {
  await boot(session(undefined, { status: 'working' }))
  act(() =>
    events().onStatusChanged?.({
      session_id: 'a',
      status: 'done',
      previous_status: 'working',
      status_since: 300,
      timestamp: 300,
      session_metadata: { read_at: 299 },
    }),
  )
  await settled()
  expect(api.reading.readAt('a')).toBe(299)
  expect(changedAt()).toBe(300)
})

it('is read at once, and unread again when the engine refuses', async () => {
  await boot(session(99))
  let refuse = (_: Error) => {}
  vi.mocked(markSessionRead).mockReturnValue(
    new Promise((_, reject) => {
      refuse = reject
    }),
  )
  let result: unknown
  await act(async () => {
    void api.reading.read('a', 100).then((r) => {
      result = r.error
    })
  })
  expect(markSessionRead).toHaveBeenCalledWith('a', 100)
  expect(api.reading.readAt('a')).toBe(100)
  await act(async () => refuse(new Error('offline')))
  await settled()
  expect(api.reading.readAt('a')).toBe(99)
  expect(result).toEqual(new Error('offline'))
})

// Prevents: "Mark unread" doing nothing for the chats from before the update.
it('marks a chat unread that has no time of its status yet', async () => {
  await boot(session(undefined, { status_since: undefined }))
  vi.mocked(markSessionUnread).mockResolvedValue(session(99))
  await act(async () => {
    expect(await api.reading.unread('a', 100)).toEqual({})
  })
  expect(api.reading.readAt('a')).toBe(99)
  expect(changedAt()).toBe(100)
})
