// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { NO_PROJECT } from '@/lib/backend/projects'
import {
  backgroundNotices,
  dismissBackgroundNotice,
} from '@/lib/background-notices'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { beginChatStart } from '@/lib/chat-start'
import {
  claimDraftSend,
  onComposerFocusRequest,
  sendDraftWhenReady,
} from '@/lib/composer-insert'
import { GOING_MS } from '@/lib/going-chats'
import {
  forgetPageForTests,
  heldMessages,
  holdMessage,
  holdOn,
  returnMessage,
} from '@/lib/held-message'
import { getIiiClient } from '@/lib/iii-client'
import { onDraftReplaced } from '@/lib/live-drafts'
import { placeWasChosen } from '@/lib/new-chat-places'
import {
  deleteAttachment,
  ensureSession,
  fetchTranscriptTail,
  getSession,
  listSessions,
  patchSessionMeta,
  putAttachment,
  setSessionDraft,
  setSessionMeta,
} from '@/lib/sessions/api'
import { deleteSessionTree } from '@/lib/sessions/delete-tree'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta, TranscriptItem } from '@/lib/sessions/types'
import { listedRows } from '@/lib/starting-rows'
import {
  saveLastModel,
  saveLastSpeed,
  saveLastThinkingLevel,
} from '@/lib/storage'
import { hearUnsentChat, isOnlyInTab } from '@/lib/unsent-chats'
import type { Attachment, Conversation } from '@/types/chat'
import {
  type ConversationsApi,
  newSessionProjectId,
  useConversations,
} from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  deleteAttachment: vi.fn(),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  ensureSession: vi.fn(),
  patchSessionMeta: vi.fn(),
  setSessionDraft: vi.fn(),
  putAttachment: vi.fn(),
  setSessionMeta: vi.fn(),
}))
vi.mock('@/lib/sessions/delete-tree', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/delete-tree')>()),
  deleteSessionTree: vi.fn(async () => ({ deleted_session_ids: [] })),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

const files = vi.hoisted(() => new Map<string, Map<string, File>>())
/** Reading files back waits for this: for a session, and for the page itself. */
const reading = vi.hoisted(() => ({
  wait: undefined as unknown,
  page: undefined as unknown,
  /** The browser's store does not answer. */
  fails: false,
}))
vi.mock('@/lib/unsent-files', async (original) => {
  const real = await original<typeof import('@/lib/unsent-files')>()
  return {
    ...real,
    keepUnsentFiles: async (chat: string, list: Attachment[]) => {
      const old = files.get(chat)
      const next = new Map<string, File>()
      for (const { id, file } of list) {
        const bytes = file ?? old?.get(id)
        if (bytes) next.set(id, bytes)
      }
      files.set(chat, next)
      real.markKept(list)
      return true
    },
    loadUnsentFiles: async (chat: string) => {
      await reading.page
      return new Map(
        [...(files.get(chat) ?? [])].map(([id, file]) => [id, { file }]),
      )
    },
    withBytes: async (chat: string, list: Attachment[]) => {
      await reading.wait
      const kept = files.get(chat)
      const attachments = list.map((a) =>
        real.isNameOnly(a) ? { ...a, file: kept?.get(a.id) } : a,
      )
      if (reading.fails) return { attachments: list, lost: [], unread: true }
      const lost = attachments.filter(real.isNameOnly).map((a) => a.name)
      return { attachments, lost, unread: false }
    },
    forgetUnsentFiles: async (chat: string) => void files.delete(chat),
    sweepUnsentFiles: async () => {},
  }
})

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

/** All that is due within `ms`, by the test's clock and not the machine's. */
const wait = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))

const newChat = () => {
  const draft = api.conversations.find((c) => c.draft)
  if (!draft) throw new Error('no new chat')
  return draft
}

beforeEach(() => {
  vi.useFakeTimers({
    toFake: [
      'setTimeout',
      'clearTimeout',
      'setInterval',
      'clearInterval',
      'Date',
    ],
  })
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
  vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
  vi.mocked(putAttachment).mockImplementation(
    async ({ name }) =>
      ({ block: { attachment_id: `at-${name}`, name } }) as never,
  )
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
})

afterEach(async () => {
  for (const { chatId } of backgroundNotices()) dismissBackgroundNotice(chatId)
  if (root) await act(async () => root?.unmount())
  root = null
  // The tests share chat ids: nothing of one is due in the next.
  vi.clearAllTimers()
  vi.useRealTimers()
  Object.assign(reading, { wait: undefined, page: undefined, fails: false })
})

describe('unsent chats', () => {
  const drafts = () => api.conversations.filter((c) => c.draft)

  it('starts a fresh chat beside a written one, and keeps both over a restart', async () => {
    await boot()
    const first = newChat().id
    await act(async () => api.setDraftText(first, 'first thought'))
    await act(async () => void api.createNew())
    const second = api.activeId as string
    expect(second).not.toBe(first)
    await act(async () => api.setDraftText(second, 'second thought'))
    await boot()
    expect(api.getDraftText(first)).toBe('first thought')
    expect(api.getDraftText(second)).toBe('second thought')
    expect(api.activeId).toBe(second)
  })

  it('hands back a blank chat instead of piling up empty ones', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => void api.createNew())
    expect(api.activeId).toBe(id)
    expect(drafts()).toHaveLength(1)
  })

  it('keeps what an unsent chat was set up with', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'fix the build'))
    await act(async () => {
      api.setModel(id, 'openai::gpt-6-astra')
      api.setWorkingDir(id, '/work/acme')
    })
    await boot()
    expect(drafts().find((c) => c.id === id)).toMatchObject({
      model: 'openai::gpt-6-astra',
      workingDir: '/work/acme',
    })
  })

  it('keeps a worktree picked for it, or the folder it goes on in', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => {
      api.setDraftText(id, 'fix the build')
      api.pickWorktree(id, false)
    })
    let other = ''
    await act(async () => {
      other = api.createNew({ text: '' })
      api.setWorkingDir(other, '/w/acme.chat-1', { keep: true })
    })
    await act(async () => api.setDraftText(other, 'and this'))
    await boot()
    expect(drafts().find((c) => c.id === id)?.pickedWorktree).toBe(false)
    expect(drafts().find((c) => c.id === other)).toMatchObject({
      workingDir: '/w/acme.chat-1',
      keepFolder: true,
    })
  })

  it('does not offer what another tab is sending, unless that comes to nothing', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'fix the build'))
    await act(async () => void api.createNew())
    const key = `iii-unsent-going:${id}`
    const tell = (value: string | null) => {
      if (value === null) localStorage.removeItem(key)
      else localStorage.setItem(key, value)
      window.dispatchEvent(new StorageEvent('storage', { key }))
    }
    const offered = () => drafts().some((c) => c.id === id)
    tell(String(Date.now()))
    await wait(2_000)
    expect(offered()).toBe(false)
    // Nor in a tab that is opened meanwhile.
    await boot()
    expect(offered()).toBe(false)
    // It could not start there.
    tell(null)
    await wait(2_000)
    expect(offered()).toBe(true)
    expect(api.getDraftText(id)).toBe('fix the build')
    // Or that tab is gone without a word.
    localStorage.setItem(key, String(Date.now()))
    await boot()
    expect(offered()).toBe(false)
    await wait(GOING_MS)
    expect(offered()).toBe(true)
  })

  it('leaves a chat that is open here as it is while another tab sends it', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'fix the build'))
    let leave = () => {}
    await act(async () => {
      leave = api.watchConversation(id)
    })
    const key = `iii-unsent-going:${id}`
    localStorage.setItem(key, String(Date.now()))
    window.dispatchEvent(new StorageEvent('storage', { key }))
    await wait(2_000)
    expect(api.getDraftText(id)).toBe('fix the build')
    // That tab writes the next words: they are followed, as always.
    const record = `iii-unsent-chat:${id}`
    const kept = JSON.parse(localStorage.getItem(record) ?? '{}')
    localStorage.setItem(record, JSON.stringify({ ...kept, text: 'and then' }))
    window.dispatchEvent(new StorageEvent('storage', { key: record }))
    await wait(2_000)
    expect(api.getDraftText(id)).toBe('and then')
    await act(async () => leave())
  })

  it('brings back its own message after a crash, whatever it told the others', async () => {
    hold('c-held', 'First')
    localStorage.setItem('iii-unsent-going:c-held', String(Date.now()))
    await boot()
    await wait(2_000)
    expect(api.getDraftText('c-held')).toBe('First')
    expect(localStorage.getItem('iii-unsent-going:c-held')).toBeNull()
  })

  it('takes no chat away by its row while its message is on its way', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'the next words'))
    const begun = beginChatStart(id)
    expect(api.discardDraft(id)).toBeNull()
    begun?.end()
    expect(api.getDraftText(id)).toBe('the next words')
  })

  it('discards one, leaves an empty chat open, and brings it back whole', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'half a thought'))
    let discarded: ReturnType<ConversationsApi['discardDraft']> = null
    await act(async () => {
      discarded = api.discardDraft(id)
    })
    expect(drafts().map((c) => c.id)).not.toContain(id)
    expect(api.getDraftText(api.activeId as string)).toBeUndefined()
    await act(async () => discarded?.undo())
    expect(api.activeId).toBe(id)
    expect(api.getDraftText(id)).toBe('half a thought')
    await boot()
    expect(api.getDraftText(id)).toBe('half a thought')
  })

  it('brings back a chat that holds only a file, bytes and all', async () => {
    await boot()
    const { id } = newChat()
    const file = new File(['a,b'], 'numbers.csv', { type: 'text/csv' })
    const chip = { id: 'chip', name: file.name, size: 3, type: file.type, file }
    await act(async () => api.setDraftAttachments(id, [chip]))
    await boot()
    await act(async () => {})
    const [back] = api.getDraftAttachments(id) ?? []
    expect(back).toMatchObject({ id: 'chip', name: 'numbers.csv' })
    expect(await back.file?.text()).toBe('a,b')
    await act(async () => api.setDraftAttachments(id, [], { reason: 'remove' }))
    await boot()
    expect(drafts().map((c) => c.id)).not.toContain(id)
  })

  it('lets go of the files once a discard stands', async () => {
    await boot()
    const { id } = newChat()
    const file = new File(['x'], 'x.txt', { type: 'text/plain' })
    const chip = { id: 'chip-2', name: 'x.txt', size: 1, type: file.type, file }
    await act(async () => api.setDraftAttachments(id, [chip]))
    let discarded: ReturnType<ConversationsApi['discardDraft']> = null
    await act(async () => {
      discarded = api.discardDraft(id)
    })
    expect(files.get(id)?.size).toBe(1)
    await act(async () => discarded?.commit())
    expect(files.has(id)).toBe(false)
  })

  it('stays gone after a restart when nobody took the discard back', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'never mind'))
    await act(async () => void api.discardDraft(id))
    await boot()
    expect(drafts().map((c) => c.id)).not.toContain(id)
  })

  it('leaves the person where they went when a discard is undone', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'half a thought'))
    let discarded: ReturnType<ConversationsApi['discardDraft']> = null
    await act(async () => {
      discarded = api.discardDraft(id)
    })
    let other = ''
    await act(async () => {
      other = api.createNew({ text: 'something else' })
    })
    await act(async () => discarded?.undo())
    expect(api.activeId).toBe(other)
    expect(drafts().map((c) => c.id)).toContain(id)
  })

  it('takes over the text kept before unsent chats were kept one by one', async () => {
    localStorage.setItem('iii-chat-new-draft', 'from the old slot')
    await boot()
    expect(api.getDraftText(newChat().id)).toBe('from the old slot')
    await boot()
    expect(
      drafts().filter((c) => api.getDraftText(c.id) === 'from the old slot'),
    ).toHaveLength(1)
    expect(localStorage.getItem('iii-chat-new-draft')).toBeNull()
  })

  const KEY = 'iii-unsent-chat:'
  const record = (id: string) =>
    JSON.parse(localStorage.getItem(KEY + id) ?? 'null')
  /** Another tab of the browser writes (or removes) a chat's record. */
  const otherTab = async (id: string, chat: object | null) => {
    if (chat) localStorage.setItem(KEY + id, JSON.stringify(chat))
    else localStorage.removeItem(KEY + id)
    await act(async () => {
      window.dispatchEvent(
        new StorageEvent('storage', {
          key: KEY + id,
          newValue: chat ? JSON.stringify(chat) : null,
        }),
      )
      await vi.advanceTimersByTimeAsync(300)
    })
  }

  it('follows what another tab writes, and never writes back what it sent', async () => {
    await boot()
    const chat = { id: 'console-other', text: 'typed elsewhere', createdAt: 5 }
    await otherTab(chat.id, chat)
    expect(api.getDraftText(chat.id)).toBe('typed elsewhere')
    await otherTab(chat.id, null)
    expect(drafts().map((c) => c.id)).not.toContain(chat.id)
    expect(record(chat.id)).toBeNull()
  })

  it('empties a chat that is open here once another tab sent it', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'only once'))
    let close = () => {}
    await act(async () => {
      close = api.watchConversation(id)
    })
    const refill = vi.fn()
    const off = onDraftReplaced(id, refill)
    await otherTab(id, null)
    expect(api.getDraftText(id)).toBeUndefined()
    expect(refill).toHaveBeenCalled()
    expect(record(id)).toBeNull()
    off()
    await act(async () => close())
  })

  it('leaves a chat ready to send where another tab emptied it', async () => {
    saveLastModel('openai::gpt-6-astra')
    saveLastThinkingLevel('high')
    saveLastSpeed('fast')
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'only once'))
    let close = () => {}
    await act(async () => {
      close = api.watchConversation(id)
    })
    await otherTab(id, null)
    const left = api.conversations.find((c) => c.id === id)
    expect(left).toMatchObject({
      model: 'openai::gpt-6-astra',
      thinkingLevel: 'high',
      speed: 'fast',
    })
    expect(left?.draftText).toBeUndefined()
    await act(async () => close())
  })

  it("keeps another tab's words as a chat of their own instead of writing over them", async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'mine'))
    // Written there, and this tab has not heard of it yet.
    localStorage.setItem(
      KEY + id,
      JSON.stringify({ ...record(id), text: 'theirs' }),
    )
    await act(async () => api.setDraftText(id, 'mine too'))
    const texts = Object.keys(localStorage)
      .filter((key) => key.startsWith(KEY))
      .map((key) => JSON.parse(localStorage.getItem(key) as string).text)
    expect(texts.sort()).toEqual(['mine too', 'theirs'])
  })

  it('keeps the chat, its words and its row when the first send fails', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'send me'))
    vi.mocked(ensureSession).mockRejectedValue(new Error('offline'))
    await act(async () => {
      api.beginFirstSend?.(id)
      // The composer empties itself into the send.
      api.setDraftText(id, '')
    })
    expect(record(id)?.text).toBe('send me')
    await act(async () => api.ensureSession(id, 'send me').catch(() => {}))
    await act(async () => {
      api.setDraftText(id, 'send me')
      api.appendMessage(id, {
        id: 'n',
        role: 'system',
        content: 'could not create the session',
        createdAt: 1,
      })
    })
    await boot()
    expect(api.getDraftText(id)).toBe('send me')
  })

  it('lets a chat go when its only file cannot be read back for the send', async () => {
    await boot()
    const { id } = newChat()
    const chip = chipOf('only')
    await act(async () => api.setDraftAttachments(id, [chip]))
    expect(record(id)?.files).toHaveLength(1)
    await act(async () => {
      api.beginFirstSend?.(id)
      api.setDraftText(id, '')
      api.setDraftAttachments(id, [])
    })
    // The send may still go through: nothing of it is let go.
    expect(files.get(id)?.size).toBe(1)
    // The browser lost it, and the send puts back the name it has.
    files.delete(id)
    const { file: _bytes, ...named } = chip
    await act(async () => {
      api.endFirstSend?.(id)
      api.setDraftText(id, '')
      api.setDraftAttachments(id, [named])
    })
    expect(api.getDraftAttachments(id) ?? []).toEqual([])
    expect(record(id)).toBeNull()
  })

  it('gives words left behind to the session that came all the same', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'the answer was lost'))
    const handlers = vi.mocked(subscribeSessionDirectory).mock.calls[0]?.[1]
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    vi.mocked(getSession).mockReturnValue(new Promise(() => {}))
    await act(async () => {
      handlers?.onCreated?.({
        session_id: id,
        title: 'x',
        status: 'idle',
        created_at: 1,
      } as never)
    })
    await wait(1_600)
    expect(vi.mocked(setSessionDraft).mock.calls[0]?.slice(0, 2)).toEqual([
      id,
      'the answer was lost',
    ])
    expect(api.getDraftText(id)).toBe('the answer was lost')
    expect(record(id)).toBeNull()
  })

  /** `session::created`, as this tab hears it. */
  const created = (id: string) =>
    act(async () => {
      const handlers = vi.mocked(subscribeSessionDirectory).mock.calls.at(-1)
      vi.mocked(getSession).mockReturnValue(new Promise(() => {}))
      handlers?.[1].onCreated?.({
        session_id: id,
        title: 'x',
        status: 'idle',
        created_at: 1,
      } as never)
    })
  const settle = () => wait(1_600)
  const chipOf = (id: string) => {
    const file = new File([id], `${id}.txt`, { type: 'text/plain' })
    return { id, name: file.name, size: 1, type: file.type, file }
  }

  it('never offers again what another tab sent, typed here or not', async () => {
    // Typed in the other tab: this one only opened it.
    const chat = { id: 'console-both', text: 'only once', createdAt: 5 }
    localStorage.setItem(KEY + chat.id, JSON.stringify(chat))
    await boot()
    await act(async () =>
      api.setDraftAttachments(chat.id, [chipOf('sent-there')]),
    )
    const refill = vi.fn()
    const off = onDraftReplaced(chat.id, refill)
    // The session comes first, the other tab clears the record right after.
    await created(chat.id)
    localStorage.removeItem(KEY + chat.id)
    await settle()
    expect(setSessionDraft).not.toHaveBeenCalled()
    expect(api.getDraftText(chat.id)).toBeUndefined()
    expect(api.getDraftAttachments(chat.id)).toBeUndefined()
    expect(refill).toHaveBeenCalled()
    off()
  })

  it('takes over what the other tab wrote after its send, without the files it sent', async () => {
    const chat = { id: 'console-on', text: 'first message', createdAt: 5 }
    localStorage.setItem(KEY + chat.id, JSON.stringify(chat))
    await boot()
    await act(async () =>
      api.setDraftAttachments(chat.id, [chipOf('sent-already')]),
    )
    await created(chat.id)
    localStorage.setItem(
      KEY + chat.id,
      JSON.stringify({ ...chat, text: 'and the next one' }),
    )
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    await settle()
    expect(api.getDraftText(chat.id)).toBe('and the next one')
    expect(api.getDraftAttachments(chat.id)).toBeUndefined()
  })

  it('leaves the composer alone when its own next words are handed over', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'typed right after'))
    const refill = vi.fn()
    const off = onDraftReplaced(id, refill)
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    await created(id)
    await settle()
    expect(setSessionDraft).toHaveBeenCalled()
    expect(refill).not.toHaveBeenCalled()
    off()
  })

  it("follows another tab's words after its own change of the folder", async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'mine'))
    localStorage.setItem(
      KEY + id,
      JSON.stringify({ ...record(id), text: 'mine, longer now' }),
    )
    await act(async () => api.setWorkingDir(id, '/work/acme'))
    expect(record(id)).toMatchObject({
      text: 'mine, longer now',
      workingDir: '/work/acme',
    })
    await otherTab(id, record(id))
    expect(api.getDraftText(id)).toBe('mine, longer now')
  })

  it('writes nothing over another tab that took the last file away and types on', async () => {
    const chip = chipOf('taken-away')
    const { file, ...named } = chip
    const chat = { id: 'console-gone', text: 'one', createdAt: 5 }
    files.set(chat.id, new Map([[chip.id, file]]))
    localStorage.setItem(
      KEY + chat.id,
      JSON.stringify({ ...chat, files: [named] }),
    )
    await boot()
    await act(async () => {})
    const clear = vi.spyOn(files, 'set').mockImplementationOnce(() => {
      // The next letter there, while this tab would clear its file.
      localStorage.setItem(
        KEY + chat.id,
        JSON.stringify({ ...chat, text: 'one two' }),
      )
      return files
    })
    await otherTab(chat.id, { ...chat, text: 'one t' })
    expect(clear).not.toHaveBeenCalled()
    expect(record(chat.id).text).toBe('one t')
    expect(api.getDraftAttachments(chat.id)).toBeUndefined()
    clear.mockRestore()
  })

  it('hands the next words over at once in the tab that sent', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'first'))
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    await act(async () => {
      api.beginFirstSend?.(id)
      api.setDraftText(id, '')
      api.setDraftText(id, 'second')
    })
    await created(id)
    await wait(20)
    expect(vi.mocked(setSessionDraft).mock.calls[0]?.slice(0, 2)).toEqual([
      id,
      'second',
    ])
    expect(record(id)).toBeNull()
  })

  it('keeps what is written while the files are read for the session', async () => {
    let done = () => {}
    reading.wait = new Promise<void>((resolve) => {
      done = resolve
    })
    await boot()
    const { id } = newChat()
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    const [stays, goes, comes] = ['stays', 'goes', 'comes'].map(chipOf)
    await act(async () => {
      api.beginFirstSend?.(id)
      api.setDraftText(id, 'the next')
      api.setDraftAttachments(id, [stays, goes])
    })
    await created(id)
    await act(async () => {
      api.setDraftText(id, 'the next words')
      api.setDraftAttachments(id, [stays, comes], { reason: 'remove' })
    })
    reading.wait = undefined
    await act(async () => done())
    await wait(20)
    expect(api.getDraftText(id)).toBe('the next words')
    expect(api.getDraftAttachments(id)?.map((a) => a.id)).toEqual([
      'stays',
      'comes',
    ])
    const saved = vi.mocked(setSessionDraft).mock.calls.map((call) => call[1])
    expect(saved).toContain('the next words')
    expect(saved).not.toContain('the next')
  })

  it('keeps the record up to date while the session does not take the words', async () => {
    await boot()
    const { id } = newChat()
    vi.mocked(setSessionDraft).mockRejectedValue(new Error('away'))
    await act(async () => {
      api.beginFirstSend?.(id)
      api.setDraftText(id, 'the next')
    })
    await created(id)
    await wait(20)
    expect(record(id)).toMatchObject({ text: 'the next' })
    await act(async () => api.setDraftText(id, 'the next words'))
    // What a reload would offer.
    expect(record(id)).toMatchObject({ text: 'the next words' })
    // Sent by now: a reload must not offer it again.
    await act(async () => api.setDraftText(id, ''))
    expect(record(id)).toBeNull()
  })

  it('takes up the record again after it was emptied, and a file that went', async () => {
    await boot()
    const { id } = newChat()
    const chip = chipOf('goes-too')
    await act(async () => api.setDraftAttachments(id, [chip]))
    vi.mocked(setSessionDraft).mockRejectedValue(new Error('away'))
    await act(async () => {
      api.beginFirstSend?.(id)
      api.setDraftText(id, 'the next')
    })
    await created(id)
    await wait(20)
    expect(record(id)).toMatchObject({ files: [{ id: 'goes-too' }] })
    // Sent: the composer clears the words, then the files.
    await act(async () => {
      api.setDraftText(id, '')
      api.setDraftAttachments(id, [], { reason: 'submit' })
    })
    expect(record(id)).toBeNull()
    await act(async () => api.setDraftText(id, 'one more'))
    expect(record(id)).toMatchObject({ text: 'one more' })
  })

  it('keeps what is typed on after another tab handed the record over', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftAttachments(id, [chipOf('stays-here')]))
    vi.mocked(setSessionDraft).mockRejectedValue(new Error('away'))
    await act(async () => {
      api.beginFirstSend?.(id)
      api.setDraftText(id, 'the next')
    })
    await created(id)
    await wait(20)
    localStorage.removeItem(KEY + id)
    await act(async () => api.setDraftText(id, 'the next words'))
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    // Tried again, with whatever changes next.
    await wait(31_000)
    await act(async () => api.rename(id, 'y'))
    await wait(2_000)
    expect(api.getDraftText(id)).toBe('the next words')
    expect(api.getDraftAttachments(id)).toMatchObject([{ id: 'stays-here' }])
    const saved = vi.mocked(setSessionDraft).mock.calls.map((call) => call[1])
    expect(saved).toContain('the next words')
  })

  it.each([
    ['', 'with files'],
    ['with files!', 'with files!'],
  ])(
    'hands over a file that only the record names, or says that it is gone (typed meanwhile: "%s")',
    async (typed, text) => {
      const id = 'console-named'
      const [there, gone] = ['there', 'gone'].map(chipOf)
      const named = [there, gone].map(({ file: _file, ...chip }) => chip)
      files.set(id, new Map([['there', there.file]]))
      localStorage.setItem(
        KEY + id,
        JSON.stringify({ id, text: 'with files', createdAt: 5, files: named }),
      )
      vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
      // The list has its session before the page has read them back.
      let read = () => {}
      reading.page = new Promise<void>((resolve) => {
        read = resolve
      })
      const session = { session_id: id, title: 'x', status: 'idle' }
      vi.mocked(listSessions).mockResolvedValue([
        { ...session, created_at: 1, updated_at: 1, message_count: 1 },
      ] as never)
      vi.mocked(getSession).mockReturnValue(new Promise(() => {}))
      await boot()
      await act(async () => {})
      // By name for now, and nothing of it is gone from the composer.
      const names = api.getDraftAttachments(id)?.map((a) => a.id)
      expect(names).toEqual(['there', 'gone'])
      if (typed) await act(async () => api.setDraftText(id, typed))
      await settle()
      const [back, ...others] = api.getDraftAttachments(id) ?? []
      expect(back).toMatchObject({ id: 'there' })
      expect(await back.file?.text()).toBe('there')
      expect(others).toEqual([])
      expect(api.getDraftText(id)).toBe(text)
      reading.page = undefined
      await act(async () => read())
      const { messages } = api.conversations.find((c) => c.id === id) ?? {}
      const said = JSON.stringify(messages).split('gone.txt could not be read')
      expect(said).toHaveLength(2)
    },
  )

  /** A reload finds the session in the list, and its record beside it. */
  const listed = async (chat: object, meta: object = {}) => {
    const id = 'console-listed'
    localStorage.setItem(
      KEY + id,
      JSON.stringify({ id, text: 'my words', createdAt: 5, ...chat }),
    )
    const session = { session_id: id, title: 'x', status: 'idle' }
    vi.mocked(listSessions).mockResolvedValue([
      { ...session, created_at: 1, updated_at: 1, message_count: 1, ...meta },
    ] as never)
    vi.mocked(getSession).mockReturnValue(new Promise(() => {}))
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    await boot()
    await act(async () => {})
    return id
  }

  it.each([undefined, 'older words'])(
    "keeps the record's words when a file comes before they are handed over (the session's: %s)",
    async (draft) => {
      const id = await listed({}, { draft })
      await act(async () => api.setDraftAttachments(id, [chipOf('new')]))
      expect(record(id)).toMatchObject({ text: 'my words' })
      await settle()
      expect(api.getDraftText(id)).toBe('my words')
      const saved = vi.mocked(setSessionDraft).mock.calls.map((c) => c[1])
      expect(saved).toContain('my words')
    },
  )

  it("adds the file that only the record names to the session's", async () => {
    const chips = ['stored', 'not-yet'].map(chipOf)
    files.set(
      'console-listed',
      new Map(chips.map(({ id, file }) => [id, file])),
    )
    const id = await listed(
      { files: chips.map(({ file: _file, ...chip }) => chip) },
      {
        draft_attachments: [
          { attachment_id: 'at-1', name: 'stored.txt', size: 1, mime: 'x' },
        ],
      },
    )
    // A letter before it is handed over, and it is still named.
    await act(async () => api.setDraftText(id, 'my words!'))
    expect(record(id)?.files).toMatchObject([
      { id: 'stored' },
      { id: 'not-yet' },
    ])
    await settle()
    expect(api.getDraftAttachments(id)).toMatchObject([
      { id: 'stored', attachmentId: 'at-1' },
      { id: 'not-yet', attachmentId: 'at-not-yet.txt' },
    ])
    // Stored once, and named in the draft before the browser lets go of it.
    expect(putAttachment).toHaveBeenCalledTimes(1)
    const [, text, ids] = vi.mocked(setSessionDraft).mock.lastCall ?? []
    expect([text, ids]).toEqual(['my words!', ['at-1', 'at-not-yet.txt']])
    expect(record(id)).toBeNull()
    expect(files.has(id)).toBe(false)
  })

  it('knows the stored copies of two files picked under one name', async () => {
    const picked = ['first', 'second'].map((id) => ({
      ...chipOf(id),
      name: 'image.png',
    }))
    files.set(
      'console-listed',
      new Map(picked.map((chip) => [chip.id, chip.file])),
    )
    const id = await listed(
      { files: picked.map(({ file: _file, ...chip }) => chip) },
      {
        draft_attachments: [
          { attachment_id: 'at-2', name: 'image-2.png', size: 1, mime: 'x' },
          { attachment_id: 'at-1', name: 'image.png', size: 1, mime: 'x' },
        ],
      },
    )
    const both = [
      { id: 'first', attachmentId: 'at-1', name: 'image.png' },
      { id: 'second', attachmentId: 'at-2', name: 'image-2.png' },
    ]
    expect(api.getDraftAttachments(id)).toMatchObject(both)
    await settle()
    expect(api.getDraftAttachments(id)).toMatchObject(both)
    expect(putAttachment).not.toHaveBeenCalled()
  })

  it.each(['image.png', 'image-2.png'])(
    'loses neither of two files of one name when only one was stored, as %s',
    async (name) => {
      const picked = ['first', 'second'].map((id) => ({
        ...chipOf(id),
        name: 'image.png',
      }))
      files.set(
        'console-listed',
        new Map(picked.map((chip) => [chip.id, chip.file])),
      )
      const id = await listed(
        { files: picked.map(({ file: _file, ...chip }) => chip) },
        {
          draft_attachments: [
            { attachment_id: 'at-one', name, size: 1, mime: 'x' },
          ],
        },
      )
      await settle()
      // Nobody can tell whose copy it is, so both are stored again.
      const sent = vi.mocked(putAttachment).mock.calls.map(([a]) => a.data)
      expect(sent).toEqual([btoa('first'), btoa('second')])
      expect(api.getDraftAttachments(id)?.map((a) => a.id)).toEqual([
        'at-one',
        'first',
        'second',
      ])
    },
  )

  it('names a stored file in the record at once, though another one fails', async () => {
    const picked = ['first', 'second'].map((id) => ({
      ...chipOf(id),
      name: 'image.png',
    }))
    files.set(
      'console-listed',
      new Map(picked.map((chip) => [chip.id, chip.file])),
    )
    const id = await listed({
      files: picked.map(({ file: _file, ...chip }) => chip),
    })
    vi.mocked(putAttachment).mockImplementation(async ({ data }) => {
      if (data === btoa('second')) throw new Error('away')
      return {
        block: { attachment_id: 'at-1', name: 'image-2.png' },
      } as never
    })
    await settle()
    // After a reload, the first has its copy for sure and the second its bytes.
    expect(record(id)?.files).toMatchObject([
      { id: 'first', attachmentId: 'at-1', name: 'image-2.png' },
      { id: 'second', name: 'image.png' },
    ])
    expect(record(id)?.files[1]).not.toHaveProperty('attachmentId')
    expect(files.get(id)?.size).toBe(2)
  })

  it('claims no copy for a file picked under a name with a number', async () => {
    const chips = ['image.png', 'image-2.png'].map((name, at) => ({
      ...chipOf(`pick-${at}`),
      name,
    }))
    files.set(
      'console-listed',
      new Map(chips.map((chip) => [chip.id, chip.file])),
    )
    // The first is stored as image-2.png: another image.png was sent before.
    await listed(
      { files: chips.map(({ file: _file, ...chip }) => chip) },
      {
        draft_attachments: [
          { attachment_id: 'at-0', name: 'image-2.png', size: 1, mime: 'x' },
        ],
      },
    )
    await settle()
    const sent = vi.mocked(putAttachment).mock.calls.map(([a]) => a.data)
    expect(sent).toEqual([btoa('pick-0'), btoa('pick-1')])
  })

  it("leaves a file's stored copy to it when another one was picked under its name", async () => {
    const { file, ...shot } = { ...chipOf('new'), name: 'image.png' }
    files.set('console-listed', new Map([['new', file]]))
    const stored = { size: shot.size, name: 'image-2.png' }
    const id = await listed(
      {
        files: [
          shot,
          { ...stored, id: 'old', type: 'x', attachmentId: 'at-2' },
        ],
      },
      { draft_attachments: [{ ...stored, attachment_id: 'at-2', mime: 'x' }] },
    )
    // The store has both names by now.
    vi.mocked(putAttachment).mockResolvedValue({
      block: { attachment_id: 'at-3', name: 'image-3.png' },
    } as never)
    await settle()
    expect(api.getDraftAttachments(id)).toMatchObject([
      { id: 'new', attachmentId: 'at-3', name: 'image-3.png' },
      { id: 'old', attachmentId: 'at-2', name: 'image-2.png' },
    ])
    expect(vi.mocked(setSessionDraft).mock.lastCall?.[2]).toEqual([
      'at-3',
      'at-2',
    ])
  })

  it("shows the open composer a file that only the session's draft has", async () => {
    const refill = vi.fn()
    const off = onDraftReplaced('console-listed', refill)
    const id = await listed(
      {},
      {
        draft_attachments: [
          { attachment_id: 'at-9', name: 'theirs.txt', size: 1, mime: 'x' },
        ],
      },
    )
    // Before anything is handed over.
    expect(refill).toHaveBeenCalledTimes(1)
    expect(api.getDraftAttachments(id)).toMatchObject([{ id: 'at-9' }])
    expect(api.getDraftText(id)).toBe('my words')
    off()
  })

  it('lets go of nothing while the draft does not name its files', async () => {
    const chip = chipOf('unnamed')
    const { file, ...named } = chip
    files.set('console-listed', new Map([[chip.id, file]]))
    const id = await listed({ files: [named] })
    vi.mocked(setSessionDraft).mockImplementation(async (_id, _text, ids) => {
      if (ids?.length) throw new Error('away')
      return undefined as never
    })
    await settle()
    expect(putAttachment).toHaveBeenCalledTimes(1)
    expect(record(id)).toMatchObject({ files: [{ id: 'unnamed' }] })
    expect(files.get(id)?.size).toBe(1)
  })

  /** One file is on its way to the session when another tab attaches a second;
   *  that tab's news has yet to come. The first is stored with `stored`. */
  const attachedElsewhere = async () => {
    const [first, second] = ['first', 'second'].map(chipOf)
    const named = [first, second].map(({ file: _file, ...chip }) => chip)
    files.set('console-listed', new Map([['first', first.file]]))
    let resolve = (_: never) => {}
    vi.mocked(putAttachment).mockImplementationOnce(
      () =>
        new Promise((done) => {
          resolve = done as typeof resolve
        }),
    )
    const id = await listed({ files: named.slice(0, 1) })
    await settle()
    expect(putAttachment).toHaveBeenCalledTimes(1)
    files.get(id)?.set('second', second.file)
    localStorage.setItem(
      KEY + id,
      JSON.stringify({ id, text: 'my words', createdAt: 5, files: named }),
    )
    const block = { attachment_id: 'at-1', name: first.name }
    return { id, stored: () => act(async () => resolve({ block } as never)) }
  }
  const both = [
    { id: 'first', attachmentId: 'at-1' },
    { id: 'second', attachmentId: 'at-second.txt' },
  ]

  it('hands over what another tab attaches while the files go to the session too', async () => {
    const { id, stored } = await attachedElsewhere()
    await stored()
    await wait(100)
    expect(vi.mocked(setSessionDraft).mock.lastCall?.[2]).toEqual([
      'at-1',
      'at-second.txt',
    ])
    expect(api.getDraftAttachments(id)).toMatchObject(both)
    expect(api.getDraftText(id)).toBe('my words')
    expect(record(id)).toBeNull()
    expect(files.has(id)).toBe(false)
  })

  it('keeps the words written here when that file is stored only later', async () => {
    const { id, stored } = await attachedElsewhere()
    vi.mocked(putAttachment).mockRejectedValueOnce(new Error('offline'))
    await stored()
    await wait(100)
    expect(files.get(id)?.has('second')).toBe(true)
    await act(async () => api.setDraftText(id, 'my newer words'))
    // Tried again, with whatever changes next.
    await wait(31_000)
    await act(async () => api.rename(id, 'y'))
    await wait(2_000)
    expect(api.getDraftText(id)).toBe('my newer words')
    expect(api.getDraftAttachments(id)).toMatchObject(both)
    expect(vi.mocked(setSessionDraft).mock.lastCall).toEqual([
      id,
      'my newer words',
      ['at-1', 'at-second.txt'],
    ])
    expect(record(id)).toBeNull()
  })

  it('leaves the composer alone when the other tab hands that file over itself', async () => {
    const { id, stored } = await attachedElsewhere()
    vi.mocked(putAttachment).mockRejectedValueOnce(new Error('offline'))
    await stored()
    await wait(100)
    // The other tab is through with it.
    localStorage.removeItem(KEY + id)
    files.delete(id)
    await wait(31_000)
    await act(async () => api.rename(id, 'y'))
    await wait(2_000)
    expect(api.getDraftText(id)).toBe('my words')
    expect(record(id)).toBeNull()
  })

  it('does not bring back a file removed here before the hand-over', async () => {
    const [gone] = [chipOf('gone')]
    const { file, ...named } = gone
    files.set('console-listed', new Map([['gone', file]]))
    // Words nobody typed: the record goes on naming the file.
    const id = await listed({ placedDraft: true, files: [named] })
    await act(async () => api.setDraftAttachments(id, [], { reason: 'remove' }))
    await settle()
    expect(putAttachment).not.toHaveBeenCalled()
    expect(api.getDraftAttachments(id) ?? []).toEqual([])
    expect(record(id)).toBeNull()
  })

  it('keeps record and files while the browser cannot read them', async () => {
    const chip = chipOf('unreadable')
    const { file, ...named } = chip
    files.set('console-listed', new Map([[chip.id, file]]))
    reading.fails = true
    reading.page = new Promise(() => {})
    const id = await listed({ files: [named] })
    await settle()
    expect(record(id)).toMatchObject({ files: [{ id: 'unreadable' }] })
    expect(files.get(id)?.size).toBe(1)
    const { messages } = api.conversations.find((c) => c.id === id) ?? {}
    expect(JSON.stringify(messages)).not.toContain('could not be read')
  })

  it('records the words with the files as they are now, place and all', async () => {
    await boot()
    const { id } = newChat()
    const chip = chipOf('placed')
    await act(async () => api.setDraftAttachments(id, [chip]))
    // In one go, as the composer does it: no render in between.
    await act(async () => {
      api.setDraftAttachments(id, [{ ...chip, offset: 4 }])
      api.setDraftText(id, 'see  for the numbers')
      const { files } = record(id) ?? {}
      expect(files).toMatchObject([{ id: 'placed', offset: 4 }])
    })
  })

  it('keeps the places when the words and the model change after them', async () => {
    await boot()
    const { id } = newChat()
    const chip = chipOf('placed')
    const places = (at: number) => new Map([['placed', at]])
    await act(async () => {
      api.setDraftAttachments(id, [chip])
      api.setDraftText(id, 'see  for the numbers', places(4))
    })
    await act(async () =>
      api.setDraftText(id, 'Please see  for the numbers', places(11)),
    )
    await act(async () => api.setModel(id, 'openai::gpt-6-astra'))
    await settle()
    expect(record(id)).toMatchObject({
      text: 'Please see  for the numbers',
      files: [{ id: 'placed', offset: 11 }],
    })
  })

  it('writes nothing over another tab when it only reads files back', async () => {
    const chip = chipOf('back')
    const { file, ...named } = chip
    const chat = { id: 'console-files', text: 'one', createdAt: 5 }
    const write = (text: string) =>
      localStorage.setItem(
        KEY + chat.id,
        JSON.stringify({ ...chat, text, files: [named] }),
      )
    write('one')
    // Typed there in the moment this tab reads the bytes.
    vi.spyOn(files, 'get').mockImplementationOnce(() => {
      write('one two')
      return new Map([['back', file]])
    })
    await boot()
    await act(async () => {})
    expect(record(chat.id).text).toBe('one two')
    expect(
      Object.keys(localStorage).filter((key) => key.startsWith(KEY)),
    ).toHaveLength(1)
    expect(api.getDraftAttachments(chat.id)?.[0].file).toBe(file)
  })

  it("keeps the first send's account and worker settings over a restart", async () => {
    await boot()
    const { id } = newChat()
    await act(async () => {
      api.setDraftText(id, 'with my account')
      api.setSessionMetadata(id, { claude_account: 'work' })
    })
    await boot()
    expect(drafts().find((c) => c.id === id)?.sessionMetadata).toMatchObject({
      claude_account: 'work',
    })
  })

  it('says so when the browser has no room, and keeps the old text slot', async () => {
    localStorage.setItem('iii-chat-new-draft', 'from the old slot')
    const setItem = vi
      .spyOn(Storage.prototype, 'setItem')
      .mockImplementation(() => {
        throw new Error('QuotaExceededError')
      })
    await boot()
    const { id } = newChat()
    expect(isOnlyInTab(id)).toBe(true)
    setItem.mockRestore()
    expect(localStorage.getItem('iii-chat-new-draft')).toBe('from the old slot')
  })

  it('voids a send that waits in a chat the person left', async () => {
    await boot()
    const { id } = newChat()
    let leave = () => {}
    await act(async () => {
      leave = api.watchConversation(id)
    })
    sendDraftWhenReady(id, 'later')
    await act(async () => {
      leave()
      await vi.advanceTimersByTimeAsync(5)
    })
    expect(claimDraftSend(id)).toBeUndefined()
  })
})

describe('unsent text in a started chat', () => {
  const session = (draft?: string): SessionMeta => ({
    session_id: 's_1',
    title: 'Parsers',
    description: '',
    status: 'done',
    metadata: {},
    created_at: 1,
    updated_at: 1,
    message_count: 2,
    ...(draft ? { draft } : {}),
  })
  /** Another browser sends `text` in the chat; its draft is saved empty. */
  const sentElsewhere = async (text: string | string[], after = session()) => {
    vi.mocked(getSession).mockResolvedValue(after)
    vi.mocked(fetchTranscriptTail).mockResolvedValue({
      items: [text].flat().map(
        (text, i) =>
          ({
            entry_id: `e_${i + 9}`,
            message: { role: 'user', content: [{ type: 'text', text }] },
          }) as unknown as TranscriptItem,
      ),
      hasMore: false,
    })
    await act(async () => {
      vi.mocked(subscribeSessionDirectory)
        .mock.calls.at(-1)?.[1]
        .onStatusChanged?.({
          session_id: 's_1',
          status: 'working',
          previous_status: 'done',
          timestamp: 2,
        } as never)
      await vi.advanceTimersByTimeAsync(1_600)
    })
  }

  it('is gone here once another browser sent it', async () => {
    vi.mocked(listSessions).mockResolvedValue([session('and by two')])
    await boot()
    expect(api.getDraftText('s_1')).toBe('and by two')
    // Written on there before it was sent.
    await sentElsewhere('and by two, please')
    expect(api.getDraftText('s_1')).toBeUndefined()
    expect(setSessionDraft).not.toHaveBeenCalled()
  })

  it.each([
    ['replaced there before the send', 'and by twelve'],
    ['deleted there, or sent and not written down yet', 'an older message'],
  ])(
    'goes, and is never saved back, when it was only read here: %s',
    async (_how, newest) => {
      vi.mocked(listSessions).mockResolvedValue([session('and by two')])
      vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
      await boot()
      expect(api.getDraftText('s_1')).toBe('and by two')
      await sentElsewhere(newest)
      await wait(600)
      expect(api.getDraftText('s_1')).toBeUndefined()
      expect(setSessionDraft).not.toHaveBeenCalled()
    },
  )

  /** Something else about the chat changes, and it is read again. */
  const recordChanges = (now: SessionMeta) => {
    vi.mocked(getSession).mockResolvedValue(now)
    return act(async () => {
      vi.mocked(subscribeSessionDirectory)
        .mock.calls.at(-1)?.[1]
        .onMetaUpdated?.({
          session_id: 's_1',
          title: 'Renamed',
          description: '',
          timestamp: Date.now(),
        } as never)
      await vi.advanceTimersByTimeAsync(400)
    })
  }
  /** Written here and saved. */
  const write = async (text: string) => {
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    await act(async () => api.setDraftText('s_1', text))
    await wait(600)
    vi.mocked(setSessionDraft).mockClear()
  }

  it('stays where it was written, and is not saved again, until its message is there', async () => {
    vi.mocked(listSessions).mockResolvedValue([session()])
    await boot()
    await write('and by three')
    await sentElsewhere('an older message')
    await wait(600)
    expect(api.getDraftText('s_1')).toBe('and by three')
    await sentElsewhere('and by three, please')
    await wait(600)
    expect(api.getDraftText('s_1')).toBeUndefined()
    expect(setSessionDraft).not.toHaveBeenCalled()
  })

  it('counts as only read again once what was written here was sent from here', async () => {
    vi.mocked(listSessions).mockResolvedValue([session()])
    await boot()
    await write('one')
    await write('')
    await recordChanges(session('two'))
    expect(api.getDraftText('s_1')).toBe('two')
    await recordChanges(session())
    await wait(600)
    expect(api.getDraftText('s_1')).toBeUndefined()
    expect(setSessionDraft).not.toHaveBeenCalled()
  })

  it('counts as only read once the open chat showed what another browser made of it', async () => {
    vi.mocked(listSessions).mockResolvedValue([session()])
    await boot()
    await write('one')
    vi.mocked(getSession).mockResolvedValue(session('one two'))
    let close = () => {}
    await act(async () => {
      close = api.watchConversation('s_1')
    })
    expect(api.getDraftText('s_1')).toBe('one two')
    await act(async () => close())
    await sentElsewhere('three')
    await wait(600)
    expect(api.getDraftText('s_1')).toBeUndefined()
    expect(setSessionDraft).not.toHaveBeenCalled()
  })

  it('stays where it was written also when the chat is renamed in between', async () => {
    vi.mocked(listSessions).mockResolvedValue([session()])
    await boot()
    await write('and by three')
    await recordChanges(session('and by three'))
    await sentElsewhere('something else')
    expect(api.getDraftText('s_1')).toBe('and by three')
    expect(setSessionDraft).not.toHaveBeenCalled()
  })

  it('goes when it was sent, whatever was sent after it', async () => {
    vi.mocked(listSessions).mockResolvedValue([session()])
    await boot()
    await write('and by three')
    await sentElsewhere(['and by three', 'and by four'])
    expect(api.getDraftText('s_1')).toBeUndefined()
  })

  it('is not saved by a composer that was only filled with it', async () => {
    vi.mocked(listSessions).mockResolvedValue([session('and by two')])
    vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
    await boot()
    await act(async () => api.setDraftText('s_1', 'and by two'))
    await wait(600)
    expect(setSessionDraft).not.toHaveBeenCalled()
    await sentElsewhere('and by two')
    expect(api.getDraftText('s_1')).toBeUndefined()
  })

  const parked = (id: string) => ({
    attachment_id: id,
    name: `${id}.txt`,
    mime: 'text/plain',
    size: 1,
    session_id: 's_1',
    sha256: 'made-up',
    created_at: 1,
  })
  const chip = (id: string): Attachment => ({
    id,
    name: `${id}.txt`,
    type: 'text/plain',
    size: 1,
    attachmentId: id,
  })
  const fileIds = () => api.getDraftAttachments('s_1')?.map((a) => a.id)

  it('is taken over as it was written on elsewhere, with a file in its words', async () => {
    const written = (draft: string) => ({
      ...session(draft),
      draft_attachments: [parked('a_1')],
    })
    const draft = 'make @attachment(id="a_1") red'
    vi.mocked(listSessions).mockResolvedValue([written(draft)])
    await boot()
    expect(api.getDraftText('s_1')).toBe('make  red')
    await sentElsewhere('plums', written(`${draft}, please`))
    expect(api.getDraftText('s_1')).toBe('make  red, please')
    expect(fileIds()).toEqual(['a_1'])
  })

  it.each([
    ['words and a file', 'my draft'],
    ['a lone file', ''],
  ])(
    'stays in the open chat it was written in, and is not saved again: %s',
    async (_what, text) => {
      vi.mocked(listSessions).mockResolvedValue([session()])
      vi.mocked(setSessionDraft).mockResolvedValue(undefined as never)
      await boot()
      let close = () => {}
      await act(async () => {
        close = api.watchConversation('s_1')
      })
      await act(async () => {
        if (text) api.setDraftText('s_1', text)
        api.setDraftAttachments('s_1', [chip('pears')])
      })
      await wait(600)
      vi.mocked(setSessionDraft).mockClear()
      await sentElsewhere('plums')
      await wait(600)
      expect(setSessionDraft).not.toHaveBeenCalled()
      expect(api.getDraftText('s_1') ?? '').toBe(text)
      expect(fileIds()).toEqual(['pears'])
      await act(async () => close())
    },
  )

  it('leaves an open composer once that very draft was sent, and is not saved again', async () => {
    vi.mocked(listSessions).mockResolvedValue([session('and by two')])
    await boot()
    let close = () => {}
    await act(async () => {
      close = api.watchConversation('s_1')
    })
    await sentElsewhere('and by two, please')
    await wait(600)
    expect(api.getDraftText('s_1')).toBeUndefined()
    expect(setSessionDraft).not.toHaveBeenCalled()
    await act(async () => close())
  })

  it('has a file where the iii app put it, also in a draft read again', async () => {
    const mark = '@attachment(id="shot")'
    const held = (draft: string) => ({
      ...session(draft),
      draft_attachments: [parked('shot')],
    })
    const place = () => api.getDraftAttachments('s_1')?.map((a) => a.offset)
    vi.mocked(listSessions).mockResolvedValue([session()])
    await boot()
    for (const [draft, text] of [
      [`make ${mark} red`, 'make  red'],
      // Written on over there: what is here is in it, so it is followed.
      [`make ${mark} red, please`, 'make  red, please'],
    ]) {
      vi.mocked(getSession).mockResolvedValue(held(draft))
      await act(async () => {
        vi.mocked(subscribeSessionDirectory)
          .mock.calls.at(-1)?.[1]
          .onMetaUpdated?.({
            session_id: 's_1',
            title: 'Renamed',
            description: '',
            timestamp: Date.now(),
          } as never)
        await vi.advanceTimersByTimeAsync(400)
      })
      expect(api.getDraftText('s_1')).toBe(text)
      expect(place()).toEqual(['make '.length])
    }
    expect(setSessionDraft).not.toHaveBeenCalled()
  })

  it('keeps a file attached here that could not be saved with the draft', async () => {
    const old = { ...session(), draft_attachments: [parked('old')] }
    vi.mocked(listSessions).mockResolvedValue([old])
    vi.mocked(setSessionDraft).mockRejectedValue(new Error('offline'))
    await boot()
    await act(async () =>
      api.setDraftAttachments('s_1', [chip('old'), chip('new')]),
    )
    await wait(600)
    await sentElsewhere('go on', old)
    expect(fileIds()).toEqual(['old', 'new'])
  })

  it('does not bring back a file that was sent here', async () => {
    const old = { ...session(), draft_attachments: [parked('old')] }
    vi.mocked(listSessions).mockResolvedValue([old])
    vi.mocked(setSessionDraft).mockRejectedValue(new Error('offline'))
    await boot()
    await act(async () =>
      api.setDraftAttachments('s_1', [], { reason: 'submit' }),
    )
    await wait(600)
    // Something else about the chat changes, and it is read again.
    vi.mocked(getSession).mockResolvedValue(old)
    await act(async () => {
      vi.mocked(subscribeSessionDirectory)
        .mock.calls.at(-1)?.[1]
        .onMetaUpdated?.({
          session_id: 's_1',
          title: 'Renamed',
          description: '',
          timestamp: 2,
        } as never)
      await vi.advanceTimersByTimeAsync(400)
    })
    expect(getSession).toHaveBeenCalled()
    expect(fileIds()).toBeUndefined()
  })

  it('does not come back after it was sent here and the emptying was not saved', async () => {
    vi.mocked(listSessions).mockResolvedValue([session('and by two')])
    vi.mocked(setSessionDraft).mockRejectedValue(new Error('offline'))
    await boot()
    // The composer empties itself into the send.
    await act(async () => api.setDraftText('s_1', ''))
    vi.mocked(getSession).mockResolvedValue(session('and by two'))
    await act(async () => {
      vi.mocked(subscribeSessionDirectory)
        .mock.calls.at(-1)?.[1]
        .onStatusChanged?.({
          session_id: 's_1',
          status: 'working',
          previous_status: 'done',
          timestamp: 2,
        } as never)
      await vi.advanceTimersByTimeAsync(1_600)
    })
    expect(api.getDraftText('s_1')).toBeUndefined()
  })

  it('stays when it was typed here and is not saved yet', async () => {
    vi.mocked(listSessions).mockResolvedValue([session('and by two')])
    vi.mocked(setSessionDraft).mockRejectedValue(new Error('offline'))
    await boot()
    await act(async () => api.setDraftText('s_1', 'and by three'))
    await sentElsewhere('and by two')
    expect(api.getDraftText('s_1')).toBe('and by three')
  })
})

const hold = (
  id: string,
  text: string,
  choices: Partial<Conversation> = {},
) => {
  // These ids are reused across tests. Start with this browser's record.
  hearUnsentChat(id)
  holdMessage({ id, ...choices } as Conversation, text, [])
}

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

  it('takes no worktree picked for one question along to the next', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.pickWorktree(id, true))
    // Still the same new chat.
    await act(async () => api.createNew())
    expect(newChat()).toMatchObject({ id, pickedWorktree: true })
    await act(async () => api.select('somewhere-else'))
    await act(async () => api.createNew())
    expect(newChat().id).toBe(id)
    expect(newChat().pickedWorktree).toBeUndefined()
  })

  it("does not start a plain new chat in another chat's worktree", async () => {
    await boot()
    const { id } = newChat()
    await act(async () => {
      api.setWorkingDir(id, '/w/acme.chat-1', { keep: true, remember: false })
      void api.moveToProject(id, 'prj_a')
    })
    await act(async () => api.select('somewhere-else'))
    await act(async () => api.createNew())
    expect(newChat()).toMatchObject({ id, workingDir: null })
    expect(newChat().keepFolder).toBeUndefined()
    // Nor in its project, which the session would be filed under.
    expect(newChat().projectId).toBeUndefined()
    expect(newChat().sessionMetadata?.project_id).toBeUndefined()
  })

  it('brings back a first message once that was typed with a blank at its end', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => api.setDraftText(id, 'Fix the build '))
    holdMessage({ id } as Conversation, 'Fix the build', [])
    forgetPageForTests()
    await boot()
    expect(api.getDraftText(id)).toBe('Fix the build')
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

  it('says which message was stopped, but for the one it opens on', async () => {
    hold('c-one', 'First')
    hold('c-two', 'Second')
    // A chat from the engine: not in the list yet, so the page opens on another.
    localStorage.setItem('iii-chat-active', 'c-from-the-engine')
    await boot()
    expect(backgroundNotices().map(({ chatId }) => chatId)).toEqual(['c-two'])
  })

  it('keeps the project of a held message after a chat without one', async () => {
    hold('c-held', 'Go', { workingDir: '/w/acme' })
    localStorage.setItem('iii-chat-new-no-project', '1')
    await boot()
    const chat = api.conversations.find((c) => c.id === 'c-held')
    expect(chat?.workingDir).toBe('/w/acme')
    expect(chat?.noProject).toBeUndefined()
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

  // Prevents: a first message refused because a folder nobody picked is gone.
  it('still knows a filled-in folder from a picked one after a reload', async () => {
    await boot()
    const { id } = newChat()
    await act(async () => {
      api.prefillWorkingDir(id, '/w/api', 'prj_api')
      api.setDraftText(id, 'half a thought')
    })
    await boot()
    expect(newChat()).toMatchObject({
      id,
      workingDir: '/w/api',
      workingDirPrefilled: true,
      workingDirAwaits: 'prj_api',
    })
  })

  it('keeps text, files and model when its project changes', async () => {
    await boot()
    const { id } = newChat()
    const file = {
      id: 'a',
      name: 'a.txt',
      file: new File(['a'], 'a.txt'),
    } as never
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
        // The harness names the chat over the first words.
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
      await wait(0)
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
        await vi.advanceTimersByTimeAsync(0)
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

describe('something unsent in a chat that was started', () => {
  const meta = {
    session_id: 's1',
    title: 'Started',
    status: 'done',
    draft: 'and then rename it',
    draft_attachments: [
      { attachment_id: 'att-1', name: 'plan.txt', size: 3, mime: 'text/plain' },
    ],
    created_at: 1,
    updated_at: 2,
    message_count: 2,
  } as SessionMeta
  const discard = async () => {
    let discarded: ReturnType<ConversationsApi['discardDraft']> = null
    await act(async () => {
      discarded = api.discardDraft('s1')
    })
    return discarded as unknown as NonNullable<
      ReturnType<ConversationsApi['discardDraft']>
    >
  }
  const names = () => api.getDraftAttachments('s1')?.map((a) => a.name)

  beforeEach(async () => {
    vi.mocked(listSessions).mockResolvedValue([meta])
    vi.mocked(deleteAttachment).mockResolvedValue(undefined as never)
    await boot()
  })

  it('is emptied by a discard, which keeps the chat, and comes back whole', async () => {
    const refill = vi.fn()
    const off = onDraftReplaced('s1', refill)
    const discarded = await discard()
    expect(api.conversations.some((c) => c.id === 's1')).toBe(true)
    expect(api.getDraftText('s1')).toBeUndefined()
    expect(names()).toBeUndefined()
    // Until the offer runs out, the stored file has to be there for the undo.
    expect(deleteAttachment).not.toHaveBeenCalled()
    await act(async () => discarded.undo())
    expect(api.getDraftText('s1')).toBe('and then rename it')
    expect(names()).toEqual(['plan.txt'])
    expect(refill).toHaveBeenCalledTimes(2)
    off()
  })

  it('lets go of the stored files once the discard stands', async () => {
    const discarded = await discard()
    await act(async () => discarded.commit())
    expect(vi.mocked(deleteAttachment).mock.calls[0]?.[0]).toEqual({
      session_id: 's1',
      attachment_id: 'att-1',
    })
  })

  it('comes back ahead of what was written there since', async () => {
    const refill = vi.fn()
    const off = onDraftReplaced('s1', refill)
    await act(async () => {
      const [file] = api.getDraftAttachments('s1') ?? []
      api.setDraftAttachments('s1', [{ ...file, offset: 4 }])
    })
    const discarded = await discard()
    await act(async () => {
      api.setDraftText('s1', 'something new')
      api.setDraftAttachments('s1', [
        { id: 'new', name: 'new.txt', size: 1, type: 'text/plain', offset: 5 },
      ])
    })
    await act(async () => discarded.undo())
    expect(api.getDraftText('s1')).toBe('and then rename it\n\nsomething new')
    expect(names()).toEqual(['plan.txt', 'new.txt'])
    expect(api.getDraftAttachments('s1')?.[0].offset).toBe(4)
    // The new file stays with the new words.
    expect(api.getDraftAttachments('s1')?.[1].offset).toBe(
      'and then rename it\n\n'.length + 5,
    )
    // The words in an open composer follow, and no stored file is let go.
    expect(refill).toHaveBeenCalledTimes(2)
    expect(deleteAttachment).not.toHaveBeenCalled()
    off()
  })

  it('keeps each file where it stood in its own words', async () => {
    const at = (id: string, offset: number) => ({
      id,
      name: `${id}.txt`,
      size: 1,
      type: 'text/plain',
      offset,
    })
    await act(async () => {
      api.setDraftText('s1', '  look here first')
      api.setDraftAttachments('s1', [at('old', 7)])
    })
    const discarded = await discard()
    await act(async () => {
      api.setDraftText('s1', 'something new')
      api.setDraftAttachments('s1', [at('new', 10)])
    })
    await act(async () => discarded.undo())
    expect(api.getDraftText('s1')).toBe('look here first\n\nsomething new')
    expect(api.getDraftAttachments('s1')).toMatchObject([
      { id: 'old', offset: 5 },
      { id: 'new', offset: 'look here first\n\n'.length + 10 },
    ])
  })

  it('has nothing to discard when its composer is empty', async () => {
    await discard()
    expect(await discard()).toBeNull()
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
