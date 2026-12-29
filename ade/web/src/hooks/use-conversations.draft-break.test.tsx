// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { onDraftReplaced } from '@/lib/draft-replaced'
import { getIiiClient } from '@/lib/iii-client'
import { reloadReady } from '@/lib/reload-hold'
import {
  fetchTranscriptTail,
  getSession,
  listSessions,
  setSessionDraft,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  setSessionDraft: vi.fn(),
  fetchTranscriptTail: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let root: Root
let close = () => {}
let connect: (state: string) => void
/** The open composer started over with new words. */
const refilled = vi.fn()
let off: () => void

const session = (draft?: string): SessionMeta => ({
  session_id: 's_1',
  title: 'Garden',
  description: '',
  status: 'done',
  metadata: {},
  created_at: 1,
  updated_at: 1,
  message_count: 1,
  ...(draft ? { draft } : {}),
})
const sent = (...messages: string[]) =>
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: messages.map((text, n) => ({
      entry_id: `m_${n}`,
      message: {
        role: 'user',
        content: [{ type: 'text', text }],
        timestamp: n + 1,
      },
    })),
    hasMore: false,
  } as never)

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
const wait = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))
const type = async (text: string) => {
  await act(async () => api.setDraftText('s_1', text))
  await wait(600)
}
const text = () => api.getDraftText('s_1') ?? ''
const goes = () => act(async () => connect('disconnected'))
const comes = async () => {
  await act(async () => connect('connected'))
  await wait(600)
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  localStorage.clear()
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: typeof connect) => {
      connect = listener
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([session()])
  vi.mocked(getSession).mockResolvedValue(session())
  vi.mocked(setSessionDraft).mockResolvedValue({ draft: null } as never)
  sent('What grows here?')
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => {
    close = api.watchConversation('s_1')
  })
  off = onDraftReplaced('s_1', refilled)
})
afterEach(async () => {
  off()
  await act(async () => close())
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it.each(['open', 'closed'])(
  'drops a draft that another device sent in the break, %s',
  async (chat) => {
    await type('water the beds')
    if (chat === 'closed') await act(async () => close())
    vi.mocked(setSessionDraft).mockClear()
    await goes()
    sent('What grows here?', 'water the beds')
    await comes()
    expect(text()).toBe('')
    expect(refilled).toHaveBeenCalled()
    expect(setSessionDraft).not.toHaveBeenCalled()
  },
)

it('saves nothing while the connection is gone, and once it is back', async () => {
  await goes()
  await type('water the beds')
  expect(setSessionDraft).not.toHaveBeenCalled()
  await act(async () => connect('connected'))
  // A page that loads anew waits until it is saved.
  await reloadReady()
  expect(setSessionDraft).toHaveBeenCalledExactlyOnceWith(
    's_1',
    'water the beds',
    [],
  )
})

it('drops what was typed in the break and sent from another device', async () => {
  await goes()
  await type('water the beds')
  sent('What grows here?', 'water the beds')
  await comes()
  expect(text()).toBe('')
  expect(setSessionDraft).not.toHaveBeenCalled()
})

it('joins what both devices wrote in the break', async () => {
  await goes()
  await type('water the beds')
  vi.mocked(getSession).mockResolvedValue(session('buy seeds'))
  await comes()
  expect(text()).toBe('buy seeds\n\nwater the beds')
  expect(refilled).toHaveBeenCalled()
  expect(setSessionDraft).toHaveBeenCalledExactlyOnceWith(
    's_1',
    'buy seeds\n\nwater the beds',
    [],
  )
})

it('keeps what is written on while the session is asked', async () => {
  await type('water the beds')
  await goes()
  sent('What grows here?', 'water the beds')
  let answer = (_meta: SessionMeta) => {}
  vi.mocked(getSession).mockReturnValue(
    new Promise((resolve) => {
      answer = resolve
    }),
  )
  await act(async () => connect('connected'))
  await type('water the beds tomorrow')
  await act(async () => answer(session()))
  await wait(600)
  expect(text()).toBe('water the beds tomorrow')
})
