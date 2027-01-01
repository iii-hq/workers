// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  ensureSession,
  fetchTranscriptTail,
  getSession,
  listSessions,
  setSessionDraft,
} from '@/lib/sessions/api'
import type { Attachment } from '@/types/chat'
import { type ConversationsApi, useConversations } from './use-conversations'

/** When the stash may let go of a prompt that is back in a chat. */

const letGo = vi.hoisted(() => vi.fn())
vi.mock('@/lib/prompt-stash', () => ({
  settleStashedIn: (id: string, isSaved: () => boolean) => {
    if (isSaved()) letGo(id)
  },
}))
/** The browser's store for files: it answers once `done` was called. */
const store = vi.hoisted(() => ({ done: [] as (() => void)[], hasRoom: true }))
vi.mock('@/lib/unsent-files', async (original) => {
  const real = await original<typeof import('@/lib/unsent-files')>()
  return {
    ...real,
    keepUnsentFiles: async (_chat: string, list: Attachment[]) => {
      if (list.length > 0)
        await new Promise<void>((resolve) => store.done.push(resolve))
      if (store.hasRoom) real.markKept(list)
      return store.hasRoom
    },
  }
})
vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  ensureSession: vi.fn(),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  setSessionDraft: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: () => () => {},
  subscribeSessionTranscript: () => () => {},
}))

const ID = 's_1'
let api: ConversationsApi
let root: Root
let onServer: string | null
let meta: object
/** Answers of saves that are held back. */
let answers: (() => void)[]

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
const write = async (text: string) => {
  await act(async () => api.setDraftText(ID, text))
  // Past the half second a save waits for the next key.
  await act(async () => vi.advanceTimersByTimeAsync(500))
}
const holdNext = () =>
  vi.mocked(setSessionDraft).mockImplementationOnce(
    (_id, text) =>
      new Promise((resolve) => {
        answers.push(() => {
          onServer = text
          resolve({} as never)
        })
      }),
  )
const answer = () => act(async () => answers.shift()?.())

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  localStorage.clear()
  onServer = null
  answers = []
  store.done = []
  store.hasRoom = true
  meta = {
    session_id: ID,
    title: 'A chat',
    description: '',
    status: 'idle',
    metadata: {},
    created_at: 1,
    updated_at: 1,
    message_count: 1,
  }
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([meta] as never)
  vi.mocked(getSession).mockResolvedValue(meta as never)
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
  vi.mocked(setSessionDraft).mockImplementation(async (_id, text) => {
    onServer = text
    return {} as never
  })
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})

afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('waits for the save of an emptied draft that is still on its way', async () => {
  await write('pears')
  letGo.mockClear()
  // Put aside: the box is empty, and saving that takes long. Then back.
  holdNext()
  await write('')
  await write('pears')
  expect(letGo).not.toHaveBeenCalled()
  await answer()
  expect(onServer).toBe('pears')
  expect(letGo).toHaveBeenCalledWith(ID)
})

it('waits for a save that is queued behind that of the words', async () => {
  holdNext()
  await write('pears')
  holdNext()
  await write('')
  await act(async () => api.setDraftText(ID, 'pears'))
  // The words are saved, but the empty draft comes after them.
  await answer()
  expect(letGo).not.toHaveBeenCalled()
  await answer()
  expect(letGo).not.toHaveBeenCalled()
  await act(async () => vi.advanceTimersByTimeAsync(500))
  expect(onServer).toBe('pears')
  expect(letGo).toHaveBeenCalledWith(ID)
})

it('keeps it when the save fails', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  vi.mocked(setSessionDraft).mockRejectedValueOnce(new Error('down'))
  await write('pears')
  expect(letGo).not.toHaveBeenCalled()
  await write('pears and plums')
  expect(letGo).toHaveBeenCalledWith(ID)
})

it('lets go when the words were saved already', async () => {
  await write('pears')
  letGo.mockClear()
  // Put aside and back before that was saved.
  await act(async () => api.setDraftText(ID, ''))
  await write('pears')
  expect(setSessionDraft).toHaveBeenCalledOnce()
  expect(letGo).toHaveBeenCalledWith(ID)
})

/** A new chat with its first message on the way, and what lets it arrive. */
async function newChatOnItsWay() {
  let made = () => {}
  vi.mocked(ensureSession).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        made = () => resolve({ meta: { ...meta, session_id: id } } as never)
      }),
  )
  let id = ''
  await act(async () => {
    id = api.createNew()
  })
  let sent: Promise<unknown> = Promise.resolve()
  await act(async () => {
    api.beginFirstSend?.(id)
    sent = api.ensureSession(id, 'hello')
  })
  return {
    id,
    made: (then = () => {}) =>
      act(async () => {
        made()
        await sent
        then()
      }),
  }
}

it('keeps one that came back while the chat got its session', async () => {
  const chat = await newChatOnItsWay()
  await act(async () => api.setDraftText(chat.id, 'pears'))
  expect(letGo).not.toHaveBeenCalled()
  holdNext()
  await chat.made()
  await act(async () => vi.advanceTimersByTimeAsync(500))
  // Any words written in that moment are the session's draft.
  expect(setSessionDraft).toHaveBeenCalledWith(chat.id, 'pears', undefined)
  expect(letGo).not.toHaveBeenCalled()
  await answer()
  expect(letGo).toHaveBeenCalledWith(chat.id)
})

it('saves nothing of a second message that is sent in the same moment', async () => {
  const chat = await newChatOnItsWay()
  await act(async () => api.setDraftText(chat.id, 'pears'))
  // Before the list knows of the session.
  await chat.made(() => api.setDraftText(chat.id, ''))
  await act(async () => vi.advanceTimersByTimeAsync(500))
  expect(onServer).toBeNull()
})

it('saves no draft for a chat in which nothing was written since', async () => {
  const chat = await newChatOnItsWay()
  await act(async () => api.setDraftText(chat.id, ''))
  await chat.made()
  await act(async () => vi.advanceTimersByTimeAsync(500))
  expect(setSessionDraft).not.toHaveBeenCalled()
})

/** A prompt with a file, back in a chat that was not sent yet. */
async function backWithFile(fileId: string) {
  let id = ''
  await act(async () => {
    id = api.createNew()
  })
  const file = new File(['x'], 'pears.txt', { type: 'text/plain' })
  const chip = { id: fileId, name: file.name, size: 1, type: file.type, file }
  await act(async () => {
    api.setDraftAttachments(id, [chip as Attachment])
    api.setDraftText(id, 'pears')
  })
  return id
}

it('lets go of a prompt with a file once an unsent chat has both', async () => {
  const id = await backWithFile('has-room')
  expect(letGo).not.toHaveBeenCalled()
  await act(async () => store.done.shift()?.())
  expect(letGo).toHaveBeenCalledWith(id)
})

it('keeps a prompt whose file the browser has no room for', async () => {
  store.hasRoom = false
  const id = await backWithFile('no-room')
  await act(async () => store.done.shift()?.())
  await act(async () => api.setDraftText(id, 'pears and plums'))
  expect(letGo).not.toHaveBeenCalled()
})

it("leaves another tab's words in another unsent chat alone", async () => {
  const KEY = 'iii-unsent-chat:console-other'
  const other = { id: 'console-other', text: 'plums', createdAt: 5 }
  await act(async () => root.unmount())
  localStorage.setItem(KEY, JSON.stringify(other))
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  // Typed on there, and this tab has not heard of it yet.
  localStorage.setItem(KEY, JSON.stringify({ ...other, text: 'plums, too' }))
  let id = ''
  await act(async () => {
    id = api.createNew()
  })
  await act(async () => api.setDraftText(id, 'pears'))
  expect(letGo).toHaveBeenCalledWith(id)
  await act(async () => api.setWorkingDir(other.id, '/work/acme'))
  expect(JSON.parse(localStorage.getItem(KEY) ?? '{}').text).toBe('plums, too')
})

it('lets go of files alone in a chat whose words were there on loading', async () => {
  const other = { id: 'console-other', text: 'plums', createdAt: 5 }
  await act(async () => root.unmount())
  localStorage.setItem('iii-unsent-chat:console-other', JSON.stringify(other))
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  const file = new File(['x'], 'pears.txt', { type: 'text/plain' })
  const chip = { id: 'alone', name: file.name, size: 1, type: file.type, file }
  await act(async () => api.setDraftAttachments(other.id, [chip as Attachment]))
  expect(letGo).not.toHaveBeenCalled()
  await act(async () => store.done.shift()?.())
  expect(letGo).toHaveBeenCalledWith(other.id)
})
