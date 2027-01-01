// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchTranscriptTail,
  getSession,
  listSessions,
  patchSessionMeta,
  setSessionMeta,
} from '@/lib/sessions/api'
import {
  type SessionDirectoryHandlers,
  subscribeSessionDirectory,
} from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  patchSessionMeta: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  setSessionMeta: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(),
  subscribeSessionTranscript: () => () => {},
}))

const OLD_MODEL = 'claude-code::claude-code/claude-opus-5-5'
const ASK =
  'give me an analysis of all the literary works of franz kafka and how each one relates to his life'
const DERIVED = 'give me an analysis of all the literary works of franz kafka…'
const TITLE = "Kafka's literary works and his life"
const meta: SessionMeta = {
  session_id: 'saved-chat',
  title: 'Saved chat',
  description: '',
  status: 'done',
  metadata: { model: OLD_MODEL, thinking_level: 'xhigh' },
  created_at: 1,
  updated_at: 2,
  message_count: 1,
}
const id = meta.session_id
let api: ConversationsApi
let connectionChanged: (state: string) => void
let directory: SessionDirectoryHandlers
let root: Root
let host: HTMLDivElement

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  localStorage.clear()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: typeof connectionChanged) => {
      connectionChanged = listener
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(subscribeSessionDirectory).mockImplementation(
    (_client, callbacks: SessionDirectoryHandlers) => {
      directory = callbacks
      return () => {}
    },
  )
  vi.mocked(listSessions).mockResolvedValue([meta])
  vi.mocked(getSession).mockResolvedValue(meta)
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
  vi.mocked(setSessionMeta).mockResolvedValue({ meta })
  await act(async () => root.render(<Probe />))
  expect(api.conversations.some((c) => c.id === id && !c.draft)).toBe(true)
  expect(setSessionMeta).not.toHaveBeenCalled()
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const ask = (n: number, content = ASK) => ({
  id: `u${n}`,
  role: 'user' as const,
  content,
  createdAt: n,
})

function titleOf() {
  return api.conversations.find((c) => c.id === id)?.title
}

describe('a chat named by its first ask', () => {
  // A session that exists before its first message (a project or Kanban
  // start, a saved draft) never passes through ensureSession's draft path.
  it('marks the opening words as provisional, for the harness to replace', async () => {
    await act(async () => api.watchConversation(id))
    await act(async () => api.appendMessage(id, ask(1)))
    expect(titleOf()).toBe(DERIVED)
    await vi.waitFor(() =>
      expect(setSessionMeta).toHaveBeenCalledWith(
        expect.objectContaining({
          session_id: id,
          title: DERIVED,
          metadata: expect.objectContaining({ title_by: 'client' }),
        }),
      ),
    )
  })

  it('patches both provisional title fields on a saved chat', async () => {
    setChatCapabilitiesForTests({ patchMeta: true })
    try {
      await act(async () => api.watchConversation(id))
      await act(async () => api.appendMessage(id, ask(1)))
      await vi.waitFor(() =>
        expect(patchSessionMeta).toHaveBeenCalledWith(
          expect.objectContaining({
            session_id: id,
            title: DERIVED,
            set: expect.objectContaining({
              title_by: 'client',
              title_left: DERIVED,
            }),
          }),
        ),
      )
    } finally {
      setChatCapabilitiesForTests(null)
    }
  })

  it('shows the title the harness wrote', async () => {
    await act(async () => api.appendMessage(id, ask(1)))
    await act(async () =>
      directory.onMetaUpdated?.({
        session_id: id,
        title: TITLE,
        description: '',
        metadata: { ...meta.metadata, title_by: 'harness' },
        timestamp: 3,
      } as never),
    )
    expect(titleOf()).toBe(TITLE)
  })

  it.each([
    ['the person', { title_manual: true }],
    ['the harness', { title_by: 'harness' }],
  ])('leaves a name %s gave alone', async (_who, named) => {
    await act(async () =>
      directory.onMetaUpdated?.({
        session_id: id,
        title: TITLE,
        description: '',
        metadata: { ...meta.metadata, ...named },
        timestamp: 3,
      } as never),
    )
    await act(async () => api.appendMessage(id, ask(1)))
    expect(titleOf()).toBe(TITLE)
    expect(setSessionMeta).not.toHaveBeenCalledWith(
      expect.objectContaining({ title: DERIVED }),
    )
  })

  it('leaves a chat alone while its first ask may be in a page not loaded', async () => {
    vi.mocked(fetchTranscriptTail).mockResolvedValue({
      items: [
        {
          entry_id: 'e_9',
          message: {
            role: 'assistant',
            content: [{ type: 'text', text: 'Done.' }],
            stop_reason: 'end',
            model: 'test',
            provider: 'test',
            timestamp: 9,
          },
        },
      ],
      hasMore: true,
      oldestEntryId: 'e_9',
    })
    await act(async () => api.watchConversation(id))
    // A reconnect whose session list lands after the transcript read.
    let listed!: (metas: SessionMeta[]) => void
    vi.mocked(listSessions).mockReturnValueOnce(
      new Promise((resolve) => {
        listed = resolve
      }),
    )
    await act(async () => connectionChanged('reconnecting'))
    await act(async () => connectionChanged('connected'))
    await act(async () => listed([meta]))
    await act(async () => api.appendMessage(id, ask(1, 'Continue')))
    expect(titleOf()).toBe('Saved chat')
    expect(setSessionMeta).not.toHaveBeenCalled()
  })

  it('marks once: a later message does not rename the chat', async () => {
    await act(async () => api.appendMessage(id, ask(1)))
    await act(async () => api.appendMessage(id, ask(2, 'and his letters too')))
    expect(titleOf()).toBe(DERIVED)
    expect(
      vi.mocked(setSessionMeta).mock.calls.filter(([write]) => write.title),
    ).toHaveLength(1)
  })
})
