// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { uploadAttachments } from '@/lib/attachments/store'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import {
  ensureSession,
  fetchTranscriptTail,
  getSession,
  listSessions,
  patchSessionMeta,
  setSessionDraft,
  setSessionMeta,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/attachments/store', async (original) => ({
  ...(await original<typeof import('@/lib/attachments/store')>()),
  uploadAttachments: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  ensureSession: vi.fn(),
  patchSessionMeta: vi.fn(),
  setSessionDraft: vi.fn(),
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

/** From here on the clock moves only when a test says so. */
const holdTheClock = () =>
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })

/** A draft is saved half a second after the last change to it. */
const draftIsSaved = () => act(async () => vi.advanceTimersByTimeAsync(600))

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
  vi.useRealTimers()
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

  it('stays open while a chat picked before it is still being read', async () => {
    await boot()
    await act(async () => api.select('still-reading'))
    expect(api.activeId).toBe('still-reading')
    let id = ''
    await act(async () => {
      id = api.createNew()
    })
    expect(api.activeId).toBe(id)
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

  /** Send the first message, write `meanwhile` before the session is there. */
  async function writeWhileItStarts(meanwhile: (id: string) => void) {
    holdTheClock()
    await boot()
    const { id } = newChat()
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
    let started = (_: unknown) => {}
    vi.mocked(ensureSession).mockReturnValue(
      new Promise((resolve) => {
        started = resolve
      }) as never,
    )
    vi.mocked(getSession).mockResolvedValue(meta)
    const sent = { id: 'sent', name: 'sent.txt', size: 1, type: 'text/plain' }
    await act(async () => {
      api.setDraftText(id, 'send me')
      api.setDraftAttachments(id, [{ ...sent, file: new File(['x'], 'sent') }])
    })
    let sending: Promise<unknown> = Promise.resolve()
    await act(async () => {
      sending = api.ensureSession(id, 'send me')
      api.setDraftText(id, '')
      api.setDraftAttachments(id, [], { reason: 'submit' })
    })
    await act(async () => meanwhile(id))
    await act(async () => {
      started({ meta })
      await sending
    })
    await draftIsSaved()
    return id
  }

  it('saves what is typed while the first message still starts the chat', async () => {
    // The next message, and not a letter more once the chat is there.
    const id = await writeWhileItStarts((id) =>
      api.setDraftText(id, 'and one more thing'),
    )
    expect(vi.mocked(setSessionDraft).mock.calls.at(-1)?.slice(0, 2)).toEqual([
      id,
      'and one more thing',
    ])
    expect(uploadAttachments).not.toHaveBeenCalled()
  })

  it('stores a file that is attached meanwhile, and only that one', async () => {
    const next = { id: 'next', name: 'next.txt', size: 1, type: 'text/plain' }
    vi.mocked(uploadAttachments).mockResolvedValue({
      uploaded: [{ id: 'next', attachmentId: 'a_next', name: 'next.txt' }],
      failures: [],
    } as never)
    const id = await writeWhileItStarts((id) =>
      api.setDraftAttachments(id, [{ ...next, file: new File(['y'], 'next') }]),
    )
    expect(
      vi.mocked(uploadAttachments).mock.calls.map(([, files]) => files[0].id),
    ).toEqual(['next'])
    expect(setSessionDraft).toHaveBeenLastCalledWith(id, null, ['a_next'])
  })

  it('saves the text a new chat came back with when something else starts it', async () => {
    holdTheClock()
    await boot()
    await act(async () => api.setDraftText(newChat().id, 'half a thought'))
    await boot()
    const { id } = newChat()
    const meta: SessionMeta = {
      session_id: id,
      title: 'from elsewhere',
      description: '',
      status: 'idle',
      metadata: {},
      created_at: 1,
      updated_at: 1,
      message_count: 0,
    }
    vi.mocked(ensureSession).mockResolvedValue({ meta } as never)
    vi.mocked(getSession).mockResolvedValue(meta)
    // Nothing went through the composer, so its text is still there.
    await act(async () => api.ensureSession(id, 'from elsewhere'))
    await draftIsSaved()
    expect(vi.mocked(setSessionDraft).mock.calls.at(-1)?.slice(0, 2)).toEqual([
      id,
      'half a thought',
    ])
  })

  it('saves nothing when nothing was written meanwhile', async () => {
    await writeWhileItStarts(() => {})
    expect(setSessionDraft).not.toHaveBeenCalled()
    expect(uploadAttachments).not.toHaveBeenCalled()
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
