// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import { getSession, listSessions } from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(async () => ({ items: [], hasMore: false })),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let root: Root
/** What the engine was asked about settling, and what it answers. */
let asked: [string, Record<string, unknown>][]
let answer: (id: string, payload: Record<string, unknown>) => unknown

const session = (id: string, at?: number): SessionMeta => ({
  session_id: id,
  title: id,
  description: '',
  status: 'done',
  metadata: at === undefined ? {} : { settled: { at, by: 'person' } },
  created_at: 1,
  updated_at: 1,
  message_count: 2,
})

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
async function boot(can: object = { settle: true }) {
  setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, loaded: true, ...can })
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => {})
}
const settledAt = (id: string) =>
  api.conversations.find((c) => c.id === id)?.settled?.at
const heard = (id: string, at: number | undefined, timestamp: number) =>
  act(async () => {
    vi.mocked(subscribeSessionDirectory)
      .mock.calls.at(-1)?.[1]
      .onMetaUpdated?.({ ...session(id, at), timestamp })
    // Events are taken together, a moment later.
    await new Promise((resolve) => setTimeout(resolve, 40))
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  asked = []
  answer = (id, payload) =>
    id === 'session::settle'
      ? { meta: session(String(payload.session_id), 50), changed: true }
      : id === 'session::reopen'
        ? { meta: session(String(payload.session_id)), changed: true }
        : { sessions: [session('far', 7)], next_cursor: null }
  vi.mocked(getIiiClient).mockResolvedValue({
    call: async (id: string, payload: Record<string, unknown>) => {
      const settles =
        id === 'session::settle' ||
        id === 'session::reopen' ||
        (id === 'session::list' && payload.settled !== undefined)
      if (!settles) return null
      asked.push([id, payload])
      return answer(id, payload)
    },
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([session('a'), session('b')])
  vi.mocked(getSession).mockImplementation(async (id) => session(id))
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

it('reads the settled ones past the end of the list, the last first', async () => {
  await boot()
  expect(asked).toHaveLength(1)
  expect(asked[0][1]).toMatchObject({
    settled: 'only',
    order: 'settled_desc',
    archived: 'exclude',
  })
  expect(settledAt('far')).toBe(7)
  expect(settledAt('a')).toBeUndefined()
})

it('asks the engine in the person’s name, and keeps its time', async () => {
  await boot()
  await act(async () => void (await api.settling.set('b', true)))
  expect(asked.at(-1)).toEqual([
    'session::settle',
    { session_id: 'b', by: 'person' },
  ])
  expect(settledAt('b')).toBe(50)
  await act(async () => void (await api.settling.set('b', false)))
  expect(asked.at(-1)).toEqual(['session::reopen', { session_id: 'b' }])
  expect(settledAt('b')).toBeUndefined()
})

it('takes it back when the engine refuses, and hands on why', async () => {
  await boot()
  const refused = { code: 'session/invalid_request', message: 'no' }
  answer = () => {
    throw refused
  }
  let result: unknown
  await act(async () => {
    result = await api.settling.set('b', true)
  })
  expect(result).toEqual({ error: refused })
  expect(settledAt('b')).toBeUndefined()
})

it('hears of what other devices settle, the later of two whichever came first', async () => {
  await boot()
  await heard('a', 60, 60)
  await heard('a', 40, 40)
  expect(settledAt('a')).toBe(60)
  await heard('a', undefined, 70)
  expect(settledAt('a')).toBeUndefined()
})

it('asks an engine without it for nothing, and shows none', async () => {
  vi.mocked(listSessions).mockResolvedValue([session('a', 1)])
  await boot({})
  expect(asked).toEqual([])
  expect(api.settling.available).toBe(false)
  expect(api.conversations.every((c) => !('settled' in c))).toBe(true)
})
