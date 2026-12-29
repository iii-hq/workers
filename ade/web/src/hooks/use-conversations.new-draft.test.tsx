// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { beginChatStart } from '@/lib/chat-start'
import { onComposerFocusRequest } from '@/lib/composer-insert'
import {
  forgetPageForTests,
  heldMessages,
  holdMessage,
  holdOn,
  returnMessage,
} from '@/lib/held-message'
import { getIiiClient } from '@/lib/iii-client'
import { placeWasChosen } from '@/lib/new-chat-places'
import {
  ensureSession,
  fetchTranscriptTail,
  getSession,
  listSessions,
  patchSessionMeta,
  setSessionDraft,
  setSessionMeta,
} from '@/lib/sessions/api'
import { deleteSessionTree } from '@/lib/sessions/delete-tree'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { listedRows } from '@/lib/starting-rows'
import type { Conversation } from '@/types/chat'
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
  setSessionDraft: vi.fn(),
}))
vi.mock('@/lib/sessions/delete-tree', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/delete-tree')>()),
  deleteSessionTree: vi.fn(async () => ({ deleted_session_ids: [] })),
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
  forgetPageForTests()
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
  sessionStorage.clear()
  forgetPageForTests()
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

const hold = (id: string, text: string, choices: Partial<Conversation> = {}) =>
  holdMessage({ id, ...choices } as Conversation, text, [])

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

  it('stores a chat that starts in a worktree there, in its own project', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setWorkingDir(id, '/w/acme'))
    // The engine keeps what the session is created with, as it is.
    vi.mocked(ensureSession).mockImplementation(async (input) => {
      const { session_id, title, metadata } = input as {
        session_id: string
        title: string
        metadata: Record<string, unknown>
      }
      return {
        meta: {
          session_id,
          title,
          description: '',
          status: 'idle',
          metadata,
          created_at: 1,
          updated_at: 1,
          message_count: 0,
        },
      } as never
    })
    setChatCapabilitiesForTests({ projects: true })
    await act(async () =>
      api.ensureSession(id, 'go', {
        workingDir: '/w/acme.chat-1',
        projectId: 'prj_a',
        keepFolder: true,
      }),
    )
    setChatCapabilitiesForTests(null)
    const stored = vi.mocked(ensureSession).mock.calls[0][0].metadata
    expect(JSON.stringify(stored)).toContain('/w/acme.chat-1')
    expect(JSON.stringify(stored)).not.toContain('"/w/acme"')
    expect(stored).toMatchObject({ project_id: 'prj_a', keep_folder: true })
    const chat = api.conversations.find((c) => c.id === id)
    expect(chat).toMatchObject({
      workingDir: '/w/acme.chat-1',
      projectId: 'prj_a',
    })
  })

  /** The engine keeps what the session is created with, as it is. */
  const engineKeeps = () =>
    vi.mocked(ensureSession).mockImplementation(async (input) => {
      const { session_id, title, metadata } = input as {
        session_id: string
        title: string
        metadata: Record<string, unknown>
      }
      const meta = {
        session_id,
        title,
        description: '',
        status: 'idle',
        metadata,
        created_at: 1,
        updated_at: 1,
        message_count: 0,
      }
      return { meta } as never
    })

  it('keeps a name picked and text typed while the chat was starting', async () => {
    await boot()
    engineKeeps()
    const { id } = newChat()
    // The send holds on to what it had when it began.
    const { ensureSession: send } = api
    await act(async () => {
      api.rename(id, 'Fix the parser')
      api.setDraftText(id, 'and then')
    })
    await act(async () => send(id, 'go'))
    expect(vi.mocked(ensureSession).mock.calls[0][0]).toMatchObject({
      title: 'Fix the parser',
    })
    await vi.waitFor(() =>
      expect(vi.mocked(setSessionDraft)).toHaveBeenCalledWith(
        id,
        'and then',
        undefined,
      ),
    )
  })

  it('does not hand out a chat that is starting, but one whose send failed', async () => {
    await boot()
    const { id } = newChat()
    const begun = beginChatStart(id)
    let other = ''
    await act(async () => {
      other = api.createNew()
    })
    expect(other).not.toBe(id)
    begun?.end()
    await act(async () => {
      api.select(id)
      api.appendMessage(id, {
        id: 'n',
        role: 'system',
        content: 'could not start this chat',
        createdAt: 1,
      })
    })
    let again = ''
    await act(async () => {
      again = api.createNew()
    })
    expect(again).toBe(id)
  })

  it("does not start a plain new chat in another chat's worktree", async () => {
    await boot()
    const { id } = newChat()
    await act(async () => {
      api.setWorkingDir(id, '/w/acme.chat-1', { keep: true, remember: false })
      api.setDraftText(id, 'typed there')
    })
    await act(async () => api.select('somewhere-else'))
    await act(async () => api.createNew())
    expect(newChat()).toMatchObject({ id, workingDir: null })
    expect(newChat().keepFolder).toBeUndefined()
    expect(api.getDraftText(id)).toBe('typed there')
  })

  it('brings back a first message a reload stopped, before what was typed since', async () => {
    hold('c-held', 'Go', { workingDir: '/w/acme', harness: 'alpha' })
    await boot()
    expect(newChat()).toMatchObject({
      id: 'c-held',
      draftText: 'Go',
      workingDir: '/w/acme',
      harness: 'alpha',
    })
    // Still held: a second reload brings it back once, not twice.
    await boot()
    expect(api.getDraftText('c-held')).toBe('Go')
    await act(async () => api.setDraftText('c-held', 'Go on'))
    await boot()
    expect(api.getDraftText('c-held')).toBe('Go on')
    // Another tab, or the browser opened again.
    sessionStorage.clear()
    await boot()
    expect(api.getDraftText(newChat().id)).toBe('Go on')
  })

  it("keeps the next chat's words apart from a message that was starting", async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'typed in the next one'))
    hold('c-held', 'Go')
    await boot()
    expect(api.getDraftText('c-held')).toBe('Go')
    expect(api.conversations.map((c) => api.getDraftText(c.id)).sort()).toEqual(
      ['Go', 'typed in the next one'],
    )
  })

  it('lists a message that is held, and hands out another new chat', async () => {
    hold('c-held', 'Go')
    await boot()
    expect(listedRows(api.conversations).map((c) => c.id)).toEqual(['c-held'])
    let other = ''
    await act(async () => {
      other = api.createNew()
    })
    expect(other).not.toBe('c-held')
    expect(listedRows(api.conversations)[0].title).toBe('Go')
    // Emptied and written anew it stays there; empty at a reload, it goes.
    await act(async () => api.setDraftText('c-held', ''))
    await act(async () => api.setDraftText('c-held', 'Stop'))
    await boot()
    expect(api.getDraftText('c-held')).toBe('Stop')
    await act(async () => api.setDraftText('c-held', ''))
    await boot()
    await vi.waitFor(() => expect(heldMessages()).toEqual([]))
    expect(listedRows(api.conversations)).toEqual([])
  })

  it('never takes the place of what is typed in the new chat', async () => {
    hold('c-held', 'Go')
    await boot()
    let next = ''
    await act(async () => {
      next = api.createNew()
    })
    await act(async () => api.setDraftText(next, 'typed in the next one'))
    await act(async () => api.setDraftText('c-held', 'Go on'))
    await boot()
    expect(api.conversations.map((c) => api.getDraftText(c.id))).toEqual([
      'typed in the next one',
      'Go on',
    ])
  })

  it('knows whose the typed words are after a change of its place', async () => {
    hold('c-held', 'Go')
    await boot()
    await act(async () => api.setDraftText('c-held', 'Go on'))
    await act(async () => api.chooseNoProject('c-held'))
    await boot()
    // Not a second chat with the same words.
    expect(
      api.conversations.map((c) => [c.id, api.getDraftText(c.id), c.noProject]),
    ).toEqual([['c-held', 'Go on', true]])
  })

  it('forgets the words of a held message with the message', async () => {
    hold('c-one', 'First')
    hold('c-two', 'Second')
    localStorage.setItem('iii-chat-new-draft', 'Second')
    localStorage.setItem('iii-chat-new-draft-owner', 'c-two')
    await boot()
    await act(async () => api.remove('c-two'))
    await boot()
    expect(api.conversations.map((c) => api.getDraftText(c.id))).toEqual([
      'First',
    ])
  })

  it('takes a draft again that a column brings back', async () => {
    await boot()
    engineKeeps()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'old words'))
    await act(async () => api.remove(id))
    await act(async () => api.restoreDraft(id, { text: 'the seed' }))
    expect(api.conversations.find((c) => c.id === id)?.draftText).toBe(
      'the seed',
    )
    await act(async () => api.ensureSession(id, 'Go'))
    expect(vi.mocked(ensureSession)).toHaveBeenCalledOnce()
  })

  it('keeps what was picked for a held message since', async () => {
    hold('c-held', 'Go', { model: 'a::gone', workingDir: '/w/acme' })
    await boot()
    await act(async () => api.setModel('c-held', 'b::two'))
    await boot()
    expect(api.conversations.find((c) => c.id === 'c-held')).toMatchObject({
      model: 'b::two',
      workingDir: '/w/acme',
    })
  })

  it('lets go of a message once a chat read from the engine has saved it', async () => {
    hold('c-held', 'Go')
    holdOn('c-held')
    vi.mocked(listSessions).mockResolvedValue([
      {
        session_id: 'c-held',
        title: 'Go',
        description: '',
        status: 'idle',
        metadata: {},
        created_at: 1,
        updated_at: 1,
        message_count: 0,
      },
    ])
    await boot()
    await vi.waitFor(() =>
      expect(api.conversations.some((c) => c.id === 'c-held')).toBe(true),
    )
    // As opening it does, after the reload.
    returnMessage('c-held')
    await act(async () => api.setDraftText('c-held', 'Go'))
    await vi.waitFor(() => expect(heldMessages(true)).toEqual([]))
  })

  it('keeps the project of a held message after a chat without one', async () => {
    hold('c-held', 'Go', { workingDir: '/w/acme' })
    localStorage.setItem('iii-chat-new-no-project', '1')
    await boot()
    const chat = api.conversations.find((c) => c.id === 'c-held')
    expect(chat?.workingDir).toBe('/w/acme')
    expect(chat?.noProject).toBeUndefined()
  })

  it('goes back to the new chat that has words in it', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'typed'))
    await act(async () => void api.createNew({ text: '' }))
    await act(async () => api.select('somewhere-else'))
    let again = ''
    await act(async () => {
      again = api.createNew()
    })
    expect(again).toBe(id)
  })

  it('hands a held message to its session, once there is one after all', async () => {
    hold('c-held', 'Go')
    await boot()
    engineKeeps()
    // The connection is gone: it stays held until the draft is saved.
    vi.mocked(setSessionDraft).mockRejectedValueOnce(new Error('offline'))
    await act(async () => api.ensureSession('c-held', 'Go'))
    await vi.waitFor(() =>
      expect(vi.mocked(setSessionDraft)).toHaveBeenCalled(),
    )
    expect(heldMessages(true)).toMatchObject([{ text: 'Go' }])
    await act(async () => api.setDraftText('c-held', 'Go'))
    await vi.waitFor(() => expect(heldMessages(true)).toEqual([]))
    expect(api.getDraftText('c-held')).toBe('Go')
    await vi.waitFor(() =>
      expect(vi.mocked(setSessionDraft).mock.lastCall?.slice(0, 2)).toEqual([
        'c-held',
        'Go',
      ]),
    )
  })

  it('takes away the session of a chat deleted while the engine made it', async () => {
    await boot()
    const { id } = newChat()
    let made = (_: unknown) => {}
    vi.mocked(ensureSession).mockReturnValue(
      new Promise((resolve) => (made = resolve)) as never,
    )
    const events = vi.mocked(subscribeSessionDirectory).mock.calls.at(-1)?.[1]
    const ensured = api.ensureSession(id, 'Go')
    await act(async () => api.remove(id))
    // The engine tells everybody before it answers.
    await act(async () =>
      events?.onCreated?.({ session_id: id, created_at: 1 } as never),
    )
    made({ meta: { session_id: id, metadata: {} } })
    await expect(ensured).rejects.toThrow('deleted')
    expect(vi.mocked(deleteSessionTree)).toHaveBeenCalledWith(id)
    expect(api.conversations.some((c) => c.id === id)).toBe(false)
  })

  it('stops a chat that is deleted while it starts', async () => {
    await boot()
    const { id } = newChat()
    const begun = beginChatStart(id)
    hold(id, 'Go')
    await act(async () => api.remove(id))
    await expect(begun?.stopped).resolves.toBe('stopped')
    begun?.end()
    expect(api.conversations.some((c) => c.id === id)).toBe(false)
    expect(heldMessages()).toEqual([])
    await expect(api.ensureSession(id, 'Go')).rejects.toThrow('deleted')
    expect(vi.mocked(ensureSession)).not.toHaveBeenCalled()
  })

  it('brings back the messages of two chats that were starting', async () => {
    hold('c-one', 'First')
    hold('c-two', 'Second')
    await boot()
    await act(async () => {})
    expect(api.getDraftText('c-one')).toBe('First')
    expect(api.getDraftText('c-two')).toBe('Second')
    expect(heldMessages().map((held) => held.chatId)).toEqual([
      'c-one',
      'c-two',
    ])
  })

  it("opens a chat in another chat's folder and project, set in one go", async () => {
    await boot()
    let id = ''
    await act(async () => {
      id = api.createNew({ text: '' })
      api.setWorkingDir(id, '/w/acme.chat-1', { keep: true, remember: false })
      void api.moveToProject(id, 'prj_a')
    })
    expect(api.conversations.find((c) => c.id === id)).toMatchObject({
      workingDir: '/w/acme.chat-1',
      keepFolder: true,
      projectId: 'prj_a',
    })
  })

  describe('a chat that asked for a worktree of its own', () => {
    const open = async () => {
      await boot()
      let id = ''
      await act(async () => {
        id = api.createNew({ text: 'Fix it' })
        api.setWorkingDir(id, '/w/acme', { remember: false, ownWorktree: true })
      })
      return id
    }
    const chatOf = (id: string) => api.conversations.find((c) => c.id === id)
    const own = { workingDir: '/w/acme', ownWorktree: true }

    it('still gets one after a restart', async () => {
      const id = await open()
      await act(async () => api.setDraftText(id, 'Fix it, please'))
      await boot()
      expect(api.getDraftText(newChat().id)).toBe('Fix it, please')
      expect(newChat()).toMatchObject(own)
    })

    it('is handed out as it is, or as a plain new chat once it is empty', async () => {
      const id = await open()
      const handedOut = async () => {
        let next = ''
        await act(async () => api.select('somewhere-else'))
        await act(async () => {
          next = api.createNew()
        })
        return next
      }
      expect(await handedOut()).toBe(id)
      expect(chatOf(id)).toMatchObject(own)
      await act(async () => api.setDraftText(id, ''))
      expect(await handedOut()).toBe(id)
      expect(chatOf(id)?.workingDir).toBeNull()
      expect(chatOf(id)?.ownWorktree).toBeUndefined()
    })

    it('goes by the settings again in a folder that is picked', async () => {
      const id = await open()
      await act(async () => api.setDraftText(id, 'Fix it, please'))
      await act(async () => api.setWorkingDir(id, '/w/other'))
      expect(chatOf(id)?.ownWorktree).toBeUndefined()
      await boot()
      expect(newChat().ownWorktree).toBeUndefined()
    })
  })

  it('gives a chat in a kept folder a fresh start when a place is picked', async () => {
    await boot()
    const { id } = newChat()
    const goOn = () => api.setWorkingDir(id, '/w/acme.chat-1', { keep: true })
    await act(async () => goOn())
    expect(newChat().keepFolder).toBe(true)
    await act(async () => api.setWorkingDir(id, '/w/acme.chat-1'))
    expect(newChat()).toMatchObject({ workingDir: '/w/acme.chat-1' })
    expect(newChat().keepFolder).toBeUndefined()
    await act(async () => goOn())
    await act(async () => api.chooseNoProject(id))
    expect(newChat().keepFolder).toBeUndefined()
  })

  it('brings a stopped message back as one whose place was chosen', async () => {
    hold('c-held', 'Go', {
      workingDir: '/w/acme',
      workingDirPrefilled: true,
      projectId: 'prj_a',
    })
    await boot()
    expect(newChat()).toMatchObject({
      workingDir: '/w/acme',
      projectId: 'prj_a',
    })
    expect(placeWasChosen(newChat())).toBe(true)
    expect(newChat().workingDirPrefilled).toBeUndefined()
  })

  it('keeps a message that was stopped without a project so, twice too', async () => {
    hold('c-held', 'Go', { noProject: true })
    await boot()
    expect(newChat().noProject).toBe(true)
    await boot()
    expect(newChat()).toMatchObject({ draftText: 'Go', noProject: true })
    // The browser was closed: only the new chat's saved text is left.
    sessionStorage.clear()
    await boot()
    expect(heldMessages()).toEqual([])
    expect(newChat()).toMatchObject({ draftText: 'Go', noProject: true })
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
    await act(async () => api.prefillWorkingDir(id, '/w/api'))
    expect(newChat()).toMatchObject({
      workingDir: '/w/api',
      workingDirPrefilled: true,
    })
    await act(async () => api.setWorkingDir(id, '/w/api'))
    expect(newChat().workingDir).toBe('/w/api')
    expect(newChat().workingDirPrefilled).toBeUndefined()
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
