// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { NO_PROJECT } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { onComposerFocusRequest } from '@/lib/composer-insert'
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
import {
  type ConversationsApi,
  newSessionProjectId,
  useConversations,
} from './use-conversations'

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

  it('has a project again after a chat that had none', async () => {
    localStorage.setItem('iii-chat-new-no-project', '1')
    await boot()
    expect(newChat().noProject).toBeUndefined()
  })

  it('comes back without a project when it was set to none', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'half a thought'))
    await act(async () => api.chooseNoProject(id))
    await boot()
    expect(newChat()).toMatchObject({
      draftText: 'half a thought',
      noProject: true,
    })
    // Said first and written then, too.
    await act(async () => api.setDraftText(newChat().id, 'more'))
    await boot()
    expect(newChat().noProject).toBe(true)
    await act(async () => api.setWorkingDir(newChat().id, '/w/api'))
    await boot()
    expect(newChat().draftText).toBe('more')
    expect(newChat().noProject).toBeUndefined()
  })

  // Prevents: "What should we build in shop?" over a chat that is then filed
  // under "No project" and has none of the shop's settings.
  it('goes by its folder again when one is picked after "no project"', async () => {
    await boot()
    const { id } = newChat()
    const shop = [{ id: 'shop', folders: ['/w/shop'] }]
    const goesTo = () => newSessionProjectId(newChat(), shop)
    await act(async () => api.moveToProject(id, 'web'))
    expect(goesTo()).toBe('web')
    await act(async () => {
      await api.moveToProject(id, NO_PROJECT)
      api.chooseNoProject(id)
    })
    expect(goesTo()).toBe(NO_PROJECT)
    await act(async () => api.setWorkingDir(id, '/w/shop'))
    expect(goesTo()).toBe('shop')
    expect(newChat().sessionMetadata).not.toHaveProperty('project_id')
  })

  it('comes back as an older version left it', async () => {
    localStorage.setItem('iii-chat-new-draft', 'half a thought')
    localStorage.setItem('iii-chat-new-no-project', '1')
    await boot()
    expect(newChat()).toMatchObject({
      draftText: 'half a thought',
      noProject: true,
    })
    // Another chat's pick changes nothing about it any more.
    localStorage.removeItem('iii-chat-new-no-project')
    await boot()
    expect(newChat().noProject).toBe(true)
    // From here on it goes by its own place, not by the last pick.
    await act(async () => api.setWorkingDir(newChat().id, '/w/api'))
    await boot()
    expect(newChat().noProject).toBeUndefined()
  })

  it('leaves what another window saved since, text and place', async () => {
    await boot()
    await act(async () => api.setDraftText(newChat().id, 'mine'))
    await boot()
    localStorage.setItem('iii-chat-new-draft', 'from another window')
    await act(async () => api.chooseNoProject(newChat().id))
    await boot()
    expect(newChat().draftText).toBe('from another window')
    expect(newChat().noProject).toBeUndefined()
  })

  it('has its session in the folder it was given while the send began', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setWorkingDir(id, '/w/link'))
    const { ensureSession: begun } = api
    await act(async () => api.setWorkingDir(id, '/w/real'))
    vi.mocked(ensureSession).mockRejectedValue(new Error('stop here'))
    await act(async () => begun(id, 'hi').catch(() => {}))
    const sent = JSON.stringify(vi.mocked(ensureSession).mock.calls[0]?.[0])
    expect(sent).toContain('/w/real')
    expect(sent).not.toContain('/w/link')
  })

  it('is made without a project when the draft says so', async () => {
    await boot()
    let id = ''
    await act(async () => {
      id = api.createNew({ text: 'pasted', noProject: true })
      // The last used folder is not filled in behind it.
      api.prefillWorkingDir(id, '/w/api')
    })
    expect(api.conversations.find((c) => c.id === id)).toMatchObject({
      noProject: true,
      workingDir: null,
    })
  })

  it('leaves the next new chat its project once that text is gone', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.chooseNoProject(id))
    await act(async () => api.setDraftText(id, 'half a thought'))
    await act(async () => api.setDraftText(id, ''))
    await boot()
    expect(newChat().noProject).toBeUndefined()
  })

  it('knows a folder that was filled in from one that was picked', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.prefillWorkingDir(id, '/w/api', 'prj_api'))
    expect(newChat()).toMatchObject({
      workingDir: '/w/api',
      workingDirPrefilled: true,
      workingDirAwaits: 'prj_api',
    })
    await act(async () => api.setWorkingDir(id, '/w/api'))
    expect(newChat().workingDir).toBe('/w/api')
    expect(newChat().workingDirPrefilled).toBeUndefined()
    expect(newChat().workingDirAwaits).toBeUndefined()
  })

  it('keeps text, files and model when its project changes', async () => {
    await boot()
    const { id } = newChat()
    const file = { id: 'a', name: 'a.txt' } as never
    await act(async () => {
      api.setDraftText(id, 'half a thought')
      api.setDraftAttachments(id, [file])
      api.setModel(id, 'maker::model')
    })
    await act(async () => api.setWorkingDir(id, '/w/web'))
    await act(async () => api.chooseNoProject(id))
    await act(async () => api.setWorkingDir(id, '/w/api'))
    expect(newChat()).toMatchObject({
      id,
      workingDir: '/w/api',
      model: 'maker::model',
    })
    expect(newChat().noProject).toBeUndefined()
    expect(api.getDraftText(id)).toBe('half a thought')
    expect(api.getDraftAttachments(id)).toEqual([file])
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

it.each([
  ['puts the caret in it with a mouse', true, 1],
  ['leaves the keyboard down with touch', false, 0],
])('hands the unsent chat back, and %s', async (_what, matches, times) => {
  vi.stubGlobal('matchMedia', () => ({ matches }))
  await boot()
  const focused = vi.fn()
  const off = onComposerFocusRequest(focused)
  const before = newChat().id
  await act(async () => expect(api.createNew()).toBe(before))
  expect(focused).toHaveBeenCalledTimes(times)
  off()
})
