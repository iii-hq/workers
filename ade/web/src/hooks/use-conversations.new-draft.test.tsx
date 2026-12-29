// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import {
  ensureSession,
  fetchTranscriptTail,
  getSession,
  listSessions,
  patchSessionMeta,
  setSessionMeta,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  ensureSession: vi.fn(),
  patchSessionMeta: vi.fn(),
  setSessionMeta: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

let api: ConversationsApi
let root: Root | null = null

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}

/** A fresh mount of the store: what a browser restart does to it. */
async function boot() {
  if (root) await act(async () => root?.unmount())
  const host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root?.render(<Probe />))
}

const newChat = () => {
  const draft = api.conversations.find((c) => c.draft)
  if (!draft) throw new Error('no new chat')
  return draft
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  localStorage.clear()
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(subscribeSessionDirectory).mockImplementation(() => () => {})
  vi.mocked(listSessions).mockResolvedValue([])
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
})

afterEach(async () => {
  if (root) await act(async () => root?.unmount())
  root = null
})

describe('the new chat across a browser restart', () => {
  it('comes back with what was typed in it', async () => {
    await boot()
    await act(async () => api.setDraftText(newChat().id, 'half a thought'))
    await boot()
    const draft = newChat()
    expect(api.getDraftText(draft.id)).toBe('half a thought')
  })

  it('forgets the text of a new chat that was removed', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'never mind'))
    await act(async () => api.remove(id))
    await boot()
    expect(api.getDraftText(newChat().id)).toBeUndefined()
  })

  it("keeps another new chat's text when one with the same text is removed", async () => {
    await boot()
    const first = newChat().id
    await act(async () => api.setDraftText(first, 'same words'))
    let second = ''
    await act(async () => {
      second = api.createNew({ text: 'other' })
    })
    await act(async () => api.setDraftText(second, 'same words'))
    await act(async () => api.remove(first))
    await boot()
    expect(api.getDraftText(newChat().id)).toBe('same words')
  })

  // Prevents: "New chat" opening on an old notice with nothing it could be about, or a
  // notice gone while the words it is about are still in the box.
  it('keeps a notice only while something is still in the box', async () => {
    await boot()
    const { id } = newChat()
    const notice = {
      id: 'n',
      role: 'system',
      content: 'Attach again.',
    } as never
    await act(async () => api.setDraftText(id, 'half a thought'))
    await act(async () => api.appendMessage(id, notice))
    await act(async () => void api.createNew())
    expect(newChat().id).toBe(id)
    expect(newChat().messages).toHaveLength(1)
    await act(async () => api.setDraftText(id, ''))
    await act(async () => void api.createNew())
    expect(newChat().id).toBe(id)
    expect(newChat().messages).toEqual([])
    // Nothing else knows of these files.
    const files = { ...(notice as object), namesFiles: true } as never
    await act(async () => api.appendMessage(id, files))
    await act(async () => void api.createNew())
    expect(newChat().messages).toEqual([files])
  })

  // Prevents: what is typed next going into the chat that was just sent.
  it('opens another one while the first message is on its way', async () => {
    await boot()
    const { id } = newChat()
    vi.mocked(ensureSession).mockReturnValue(new Promise(() => {}))
    await act(async () => void api.ensureSession(id, 'send me'))
    let next = ''
    await act(async () => {
      next = api.createNew()
    })
    expect(next).not.toBe(id)
  })

  it('starts empty once what was typed was sent', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'send me'))
    const meta: SessionMeta = {
      session_id: id,
      title: 'send me',
      description: '',
      status: 'idle',
      metadata: {},
      created_at: 1,
      updated_at: 1,
      message_count: 0,
    }
    vi.mocked(ensureSession).mockResolvedValue({ meta } as never)
    vi.mocked(getSession).mockResolvedValue(meta)
    await act(async () => api.ensureSession(id, 'send me'))
    await boot()
    expect(api.getDraftText(newChat().id)).toBeUndefined()
  })

  it('records the harness the person picked when it creates the session (D14)', async () => {
    setChatCapabilitiesForTests({ harnesses: true })
    try {
      await boot()
      const { id } = newChat()
      await act(async () => api.setHarness(id, 'alpha', null))
      expect(newChat().harness).toBe('alpha')
      // The harness's own starting model lands on the same draft.
      await act(async () => api.setHarness(id, 'alpha', 'alpha/one'))
      expect(newChat().model).toBe('alpha/one')
      const meta: SessionMeta = {
        session_id: id,
        title: 'hi',
        description: '',
        status: 'idle',
        harness: 'alpha',
        metadata: {},
        created_at: 1,
        updated_at: 1,
        message_count: 0,
      }
      vi.mocked(ensureSession).mockResolvedValue({ meta } as never)
      vi.mocked(getSession).mockResolvedValue(meta)
      await act(async () => api.ensureSession(id, 'hi'))
      expect(vi.mocked(ensureSession).mock.calls[0]?.[0]).toMatchObject({
        session_id: id,
        harness: 'alpha',
        // Its agent may name the conversation over the first words.
        metadata: { title_by: 'client' },
      })
    } finally {
      setChatCapabilitiesForTests(null)
    }
  })

  it('moves a started chat to the harness it was switched to, and clears its model, effort and speed here only', async () => {
    setChatCapabilitiesForTests({ harnesses: true })
    try {
      await boot()
      const { id } = newChat()
      await act(async () => api.setHarness(id, 'alpha', 'alpha/one'))
      const meta: SessionMeta = {
        session_id: id,
        title: 'hi',
        description: '',
        status: 'idle',
        harness: 'alpha',
        metadata: { model: 'alpha/one', thinking_level: 'high', speed: 'fast' },
        created_at: 1,
        updated_at: 1,
        message_count: 1,
      }
      vi.mocked(ensureSession).mockResolvedValue({ meta } as never)
      vi.mocked(getSession).mockResolvedValue(meta)
      await act(async () => api.ensureSession(id, 'hi'))
      // Let the hydration read-back land before the switch.
      await act(async () => new Promise((resolve) => setTimeout(resolve, 0)))
      const chat = () => api.conversations.find((c) => c.id === id)
      expect(chat()).toMatchObject({
        model: 'alpha/one',
        thinkingLevel: 'high',
        speed: 'fast',
      })
      vi.mocked(patchSessionMeta).mockClear()
      vi.mocked(setSessionMeta).mockClear()

      await act(async () => api.setHarness(id, 'beta'))
      expect(chat()).toMatchObject({
        harness: 'beta',
        model: null,
        thinkingLevel: 'default',
        speed: 'standard',
      })
      // harness::switch already cleared them on the session: nothing is written back.
      expect(patchSessionMeta).not.toHaveBeenCalled()
      expect(setSessionMeta).not.toHaveBeenCalled()

      // The new harness's starting model fills the empty choice, and only that;
      // a repeat of the switch (or the meta event) keeps it.
      await act(async () => api.setHarness(id, 'beta', 'beta/one'))
      await act(async () => api.setHarness(id, 'beta', 'beta/two'))
      await act(async () => api.setHarness(id, 'beta'))
      expect(chat()?.model).toBe('beta/one')

      // A metadata write in the same tick as a switch never sends the old agent's model back.
      await act(async () => {
        api.setHarness(id, 'gamma')
        api.setThinkingLevel(id, 'low')
        await new Promise((resolve) => setTimeout(resolve, 0))
      })
      const written = JSON.stringify(vi.mocked(setSessionMeta).mock.calls)
      expect(written).toContain('"thinking_level":"low"')
      expect(written).not.toContain('beta/one')
    } finally {
      setChatCapabilitiesForTests(null)
    }
  })

  it('sends no harness to an engine without the catalogue, and starts on the default', async () => {
    await boot()
    const { id } = newChat()
    const meta: SessionMeta = {
      session_id: id,
      title: 'hi',
      description: '',
      status: 'idle',
      metadata: {},
      created_at: 1,
      updated_at: 1,
      message_count: 0,
    }
    vi.mocked(ensureSession).mockResolvedValue({ meta } as never)
    vi.mocked(getSession).mockResolvedValue(meta)
    await act(async () => api.ensureSession(id, 'hi'))
    expect(vi.mocked(ensureSession).mock.calls[0]?.[0]).not.toHaveProperty(
      'harness',
    )
  })
})
