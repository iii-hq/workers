// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { setChatWindowSessionForTests } from '@/lib/chat-window-identity'
import { getIiiClient } from '@/lib/iii-client'
import { listSessions } from '@/lib/sessions/api'
import { loadActiveId, saveActiveId } from '@/lib/storage'
import { type ConversationsApi, useConversations } from './use-conversations'

/** The store in a window that is one chat's own (`#/chat/<id>`). */

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(async () => null),
  fetchTranscriptTail: vi.fn(async () => ({ items: [], hasMore: false })),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: () => () => {},
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let root: Root
function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
const session = (session_id: string) => ({
  session_id,
  title: session_id,
  description: '',
  status: 'idle' as const,
  metadata: {},
  created_at: 1,
  updated_at: 1,
  message_count: 1,
})
async function boot(own: string | null) {
  setChatWindowSessionForTests(own)
  await act(async () => root.render(<Probe />))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue(
    ['first', 'another', 's_1'].map(session),
  )
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatWindowSessionForTests(null)
  vi.unstubAllGlobals()
})

it("is on that chat, and the main window's choice stays", async () => {
  saveActiveId('another')
  await boot('s_1')
  expect(api.activeId).toBe('s_1')
  expect(loadActiveId()).toBe('another')
})

it('a main window remembers the chat picked in it', async () => {
  saveActiveId('another')
  await boot(null)
  await act(async () => api.select('first'))
  expect(loadActiveId()).toBe('first')
})
