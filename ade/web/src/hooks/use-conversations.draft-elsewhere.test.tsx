// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { uploadAttachments } from '@/lib/attachments/store'
import { getIiiClient } from '@/lib/iii-client'
import { onDraftReplaced } from '@/lib/live-drafts'
import {
  fetchTranscriptTail,
  getSession,
  listSessions,
  setSessionDraft,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Attachment } from '@/types/chat'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/attachments/store', async (original) => ({
  ...(await original<typeof import('@/lib/attachments/store')>()),
  uploadAttachments: vi.fn(),
}))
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
let close: () => void
let connect: (state: string) => void
/** The open composer was given new words. */
const refilled = vi.fn()

const file = (id: string) => ({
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
const session = (draft?: string, ...files: string[]): SessionMeta => ({
  session_id: 's_1',
  title: 'Parsers',
  description: '',
  status: 'done',
  metadata: {},
  created_at: 1,
  updated_at: 1,
  message_count: 2,
  ...(draft ? { draft } : {}),
  ...(files.length > 0 ? { draft_attachments: files.map(file) } : {}),
})
/** What the session holds by now, written in another browser. */
const elsewhere = (draft?: string, ...files: string[]) =>
  vi.mocked(getSession).mockResolvedValue(session(draft, ...files))

/** The read takes until its answer is given. */
const answersLater = () => {
  let answer = (_meta: SessionMeta) => {}
  vi.mocked(getSession).mockReturnValue(
    new Promise((resolve) => {
      answer = resolve
    }),
  )
  return (meta: SessionMeta) => act(async () => answer(meta))
}

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
const open = () =>
  act(async () => {
    close = api.watchConversation('s_1')
  })
const comeBack = () =>
  act(async () => void window.dispatchEvent(new Event('focus')))
const type = (text: string) => act(async () => api.setDraftText('s_1', text))
const wait = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))
const text = () => api.getDraftText('s_1')
const files = () => api.getDraftAttachments('s_1')?.map((a) => a.id)

/** This browser reads the list while the session's draft is `draft`. */
async function boot(draft?: string, ...parked: string[]) {
  vi.mocked(listSessions).mockResolvedValue([session(draft, ...parked)])
  elsewhere(draft, ...parked)
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  localStorage.clear()
  close = () => {}
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      connect = listener
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(setSessionDraft).mockResolvedValue({ draft: null, attachments: [] })
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
})
afterEach(async () => {
  await act(async () => close())
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('shows what another browser wrote when the chat is opened', async () => {
  await boot()
  elsewhere('written over there', 'plan')
  const off = onDraftReplaced('s_1', refilled)
  await open()
  expect(text()).toBe('written over there')
  expect(files()).toEqual(['plan'])
  expect(refilled).toHaveBeenCalledOnce()
  // Going on from there saves both, not the text alone over nothing.
  await type('written over there, and here')
  await wait(600)
  expect(setSessionDraft).toHaveBeenCalledExactlyOnceWith(
    's_1',
    'written over there, and here',
    undefined,
  )
  off()
})

it('looks again when the person comes back to the window', async () => {
  await boot('one')
  await open()
  elsewhere('one, two')
  await comeBack()
  expect(text()).toBe('one, two')
  elsewhere('one, two, three')
  await act(
    async () => void document.dispatchEvent(new Event('visibilitychange')),
  )
  expect(text()).toBe('one, two, three')
})

it('reads the place the iii app gave a file as no words of the draft', async () => {
  const places = () => api.getDraftAttachments('s_1')?.map((a) => a.offset)
  await boot('make @attachment(id="plan") red', 'plan')
  const off = onDraftReplaced('s_1', refilled)
  await open()
  await comeBack()
  expect(text()).toBe('make  red')
  expect(refilled).not.toHaveBeenCalled()
  elsewhere('make it @attachment(id="plan") red', 'plan')
  await comeBack()
  expect(text()).toBe('make it  red')
  expect(files()).toEqual(['plan'])
  expect(places()).toEqual(['make it '.length])
  await wait(600)
  expect(setSessionDraft).not.toHaveBeenCalled()
  off()
})

it('follows a file that was only moved in the words, and saves nothing for it', async () => {
  const places = () => api.getDraftAttachments('s_1')?.map((a) => a.offset)
  await boot('make @attachment(id="plan") it  red', 'plan')
  const off = onDraftReplaced('s_1', refilled)
  await open()
  // The composer has it now: its chips say no place.
  await act(async () =>
    api.setDraftAttachments('s_1', [chip('plan')], { reason: 'hydrate' }),
  )
  await comeBack()
  expect(refilled).not.toHaveBeenCalled()
  elsewhere('make  it @attachment(id="plan") red', 'plan')
  await comeBack()
  expect(text()).toBe('make  it  red')
  expect(places()).toEqual(['make  it '.length])
  expect(refilled).toHaveBeenCalledOnce()
  await comeBack()
  expect(refilled).toHaveBeenCalledOnce()
  // Once written on here, the place is this composer's to say.
  await type('make  it  red, please')
  elsewhere('make @attachment(id="plan") it  red', 'plan')
  await comeBack()
  expect(places()).toEqual(['make  it '.length])
  await wait(600)
  expect(setSessionDraft).toHaveBeenCalledOnce()
  off()
})

it('follows a file that was moved before the chat was opened here', async () => {
  await boot('make @attachment(id="plan") it  red', 'plan')
  const off = onDraftReplaced('s_1', refilled)
  elsewhere('make  it @attachment(id="plan") red', 'plan')
  // The composer reports its chips before the chat counts as open.
  await act(async () =>
    api.setDraftAttachments('s_1', [chip('plan')], { reason: 'hydrate' }),
  )
  await open()
  expect(api.getDraftAttachments('s_1')?.map((a) => a.offset)).toEqual([
    'make  it '.length,
  ])
  expect(refilled).toHaveBeenCalledOnce()
  expect(setSessionDraft).not.toHaveBeenCalled()
  // Closed and opened again: nothing has changed since.
  await act(async () => close())
  await act(async () =>
    api.setDraftAttachments('s_1', [chip('plan')], { reason: 'hydrate' }),
  )
  await open()
  expect(refilled).toHaveBeenCalledOnce()
  off()
})

it('leaves the composer alone when nothing has changed', async () => {
  await boot('one', 'plan')
  const off = onDraftReplaced('s_1', refilled)
  await open()
  await comeBack()
  await type('one more')
  await wait(600)
  elsewhere('one more', 'plan')
  await comeBack()
  expect(text()).toBe('one more')
  expect(refilled).not.toHaveBeenCalled()
  off()
})

it('keeps what is typed until the answer comes, below what was there', async () => {
  await boot()
  const answer = answersLater()
  await open()
  await type('mine')
  // Its own save went over the other's text by then.
  await wait(600)
  expect(setSessionDraft).toHaveBeenCalledWith('s_1', 'mine', undefined)
  await answer(session('theirs', 'plan'))
  expect(text()).toBe('theirs\n\nmine')
  await wait(600)
  expect(setSessionDraft).toHaveBeenLastCalledWith('s_1', 'theirs\n\nmine', [
    'plan',
  ])
})

it('does not take its own save for another browser’s', async () => {
  await boot()
  const answer = answersLater()
  await open()
  await type('min')
  await wait(600)
  await type('mine')
  await answer(session('min'))
  expect(text()).toBe('mine')
})

it('does not read while its own words are on their way', async () => {
  await boot('one')
  await open()
  vi.mocked(getSession).mockClear()
  await type('one more')
  await comeBack()
  expect(getSession).not.toHaveBeenCalled()
  expect(text()).toBe('one more')
})

it('keeps a draft that is empty over there, and its files', async () => {
  await boot('one', 'plan')
  await open()
  elsewhere()
  await comeBack()
  expect(text()).toBe('one')
  expect(files()).toEqual(['plan'])
})

it('keeps a file attached here meanwhile beside the ones from there', async () => {
  await boot()
  const answer = answersLater()
  await open()
  await act(async () => api.setDraftAttachments('s_1', [chip('mine')]))
  await answer(session('theirs', 'plan'))
  expect(text()).toBe('theirs')
  expect(files()).toEqual(['plan', 'mine'])
  await wait(600)
  expect(setSessionDraft).toHaveBeenLastCalledWith('s_1', 'theirs', [
    'plan',
    'mine',
  ])
})

it('keeps a file that is still being stored', async () => {
  await boot()
  const answer = answersLater()
  await open()
  let store = () => {}
  vi.mocked(uploadAttachments).mockReturnValue(
    new Promise((resolve) => {
      store = () =>
        resolve({ uploaded: [{ ...chip('stored') }], failures: [] } as never)
    }),
  )
  const big = {
    ...chip('big'),
    attachmentId: undefined,
    file: new File([], 'b'),
  }
  await act(async () => api.setDraftAttachments('s_1', [big]))
  await answer(session('theirs', 'plan'))
  expect(files()).toEqual(['plan', 'big'])
  await act(async () => store())
  await wait(600)
  expect(setSessionDraft).toHaveBeenLastCalledWith('s_1', 'theirs', [
    'plan',
    'stored',
  ])
})

it('keeps what a read of the list brought and the composer did not show', async () => {
  await boot('one')
  await open()
  await wait(6_000)
  vi.mocked(listSessions).mockResolvedValue([session('one and two')])
  elsewhere('one and two')
  await act(async () => api.retryConversations())
  await type('one!')
  await wait(600)
  expect(text()).toBe('one and two!')
})

it('keeps only what they wrote on once its beginning was sent from here', async () => {
  await boot('one')
  await open()
  await wait(6_000)
  elsewhere('one and two')
  // The composer empties itself into the send.
  await type('')
  await wait(600)
  expect(text()).toBe('and two')
  expect(vi.mocked(setSessionDraft).mock.lastCall?.[1]).toBe('and two')
})

it('saves their draft again when a message was sent here meanwhile', async () => {
  await boot()
  const answer = answersLater()
  await open()
  await type('mine')
  await act(async () => {
    api.setDraftText('s_1', '')
    api.setDraftAttachments('s_1', [], { reason: 'submit' })
  })
  await answer(session('theirs', 'plan'))
  expect(text()).toBe('theirs')
  await wait(600)
  expect(setSessionDraft).toHaveBeenLastCalledWith('s_1', 'theirs', ['plan'])
})

it('looks after the connection was gone, and fills the open composer', async () => {
  await boot('one')
  await open()
  const off = onDraftReplaced('s_1', refilled)
  await act(async () => connect('reconnecting'))
  // The list is read again as well: that alone changes no composer.
  vi.mocked(listSessions).mockResolvedValue([session('one, two')])
  elsewhere('one, two')
  await act(async () => connect('connected'))
  await wait(0)
  expect(refilled).toHaveBeenCalledOnce()
  expect(text()).toBe('one, two')
  off()
})

it('looks at the first key after a pause, in a window that kept the focus', async () => {
  await boot()
  await open()
  elsewhere('long, from the phone')
  await wait(60_000)
  vi.mocked(getSession).mockClear()
  await type('o')
  expect(text()).toBe('long, from the phone\n\no')
  await type('long, from the phone\n\non')
  await wait(600)
  expect(getSession).toHaveBeenCalledOnce()
  expect(setSessionDraft).toHaveBeenLastCalledWith(
    's_1',
    'long, from the phone\n\non',
    [],
  )
})

it('reads again after a reconnect though a read was still under way', async () => {
  await boot('one')
  const late = answersLater()
  await open()
  await act(async () => connect('reconnecting'))
  elsewhere('one, two')
  await act(async () => connect('connected'))
  await wait(0)
  expect(text()).toBe('one, two')
  await late(session('one, and old'))
  expect(text()).toBe('one, two')
})

it('looks as well when a file comes first after a pause', async () => {
  await boot()
  await open()
  elsewhere('long, from the phone')
  await wait(60_000)
  await act(async () => api.setDraftAttachments('s_1', [chip('mine')]))
  await wait(600)
  expect(text()).toBe('long, from the phone')
  expect(setSessionDraft).toHaveBeenLastCalledWith(
    's_1',
    'long, from the phone',
    ['mine'],
  )
})

it('keeps its words when there is only a file over there', async () => {
  await boot('long')
  await open()
  elsewhere(undefined, 'plan')
  await comeBack()
  expect(text()).toBe('long')
  expect(files()).toEqual(['plan'])
  await wait(600)
  expect(setSessionDraft).toHaveBeenLastCalledWith('s_1', 'long', ['plan'])
})

it('ignores an older catch-up answer after another window supplies its draft', async () => {
  await boot('before')
  const answer = answersLater()
  await open()
  await act(async () =>
    api.heardDraft({
      id: 's_1',
      page: 'other-window',
      n: 1,
      since: 0,
      heard: {},
      savedAt: Date.now(),
      text: 'newer window words',
      files: [],
      over: { text: 'before', attachmentIds: [] },
    }),
  )
  await answer(session('older phone words'))
  expect(text()).toBe('newer window words')
  await wait(600)
  expect(setSessionDraft).not.toHaveBeenCalled()
})

it('does not resurrect a saved draft after a catch-up read replaced it', async () => {
  await boot('before')
  await open()
  await type('my old words')
  await wait(600)
  elsewhere('the phone replaced them')
  await comeBack()
  expect(text()).toBe('the phone replaced them')
  await act(async () =>
    api.heardDraft({
      id: 's_1',
      page: 'other-window',
      n: 1,
      since: 0,
      heard: {},
      savedAt: Date.now(),
      text: 'the next edit',
      files: [],
      over: { text: 'the phone replaced them', attachmentIds: [] },
    }),
  )
  expect(text()).toBe('the next edit')
})

it('reads attachment positions through the same parser during a window handoff', async () => {
  await boot()
  elsewhere('make @attachment(id="plan") red', 'plan')
  await act(async () => api.readDraft('s_1'))
  expect(text()).toBe('make  red')
  expect(api.getDraftAttachments('s_1')).toMatchObject([
    { attachmentId: 'plan', offset: 'make '.length },
  ])
  await open()
  await comeBack()
  expect(text()).toBe('make  red')
  expect(files()).toEqual(['plan'])
  expect(setSessionDraft).not.toHaveBeenCalled()
})

describe('an open composer, once its words were sent elsewhere', () => {
  const message = (words: string, ...ids: string[]) => ({
    entry_id: 'e_9',
    message: {
      role: 'user',
      timestamp: 9,
      content: [
        { type: 'text', text: words },
        ...ids.map((id) => ({
          type: 'file',
          attachment_id: id,
          name: `${id}.txt`,
          mime: 'text/plain',
          size: 1,
        })),
      ],
    },
  })
  /** Another browser sent it: the session is empty, the chat has a message. */
  const sentElsewhere = (words: string, ...ids: string[]) => {
    elsewhere()
    vi.mocked(fetchTranscriptTail).mockResolvedValue({
      items: [message(words, ...ids)],
      hasMore: false,
    } as never)
  }
  /** The composer opens, and reports what it was filled with. */
  const show = async (words: string, ...ids: string[]) => {
    await boot(words, ...ids)
    await open()
    await type(words)
    await wait(600)
    vi.mocked(setSessionDraft).mockClear()
  }

  it('is empty, and saves nothing', async () => {
    await show('water the beds', 'plan')
    const off = onDraftReplaced('s_1', refilled)
    sentElsewhere('water the beds', 'plan')
    await comeBack()
    expect(text()).toBeUndefined()
    expect(files() ?? []).toEqual([])
    expect(refilled).toHaveBeenCalledOnce()
    await wait(5_000)
    expect(setSessionDraft).not.toHaveBeenCalled()
    await type('and the roses')
    await wait(600)
    expect(vi.mocked(setSessionDraft).mock.lastCall?.[1]).toBe('and the roses')
    off()
  })

  it('is empty also when the list was read again before', async () => {
    await boot('water the beds')
    await open()
    sentElsewhere('water the beds')
    vi.mocked(listSessions).mockResolvedValue([session()])
    await act(async () => void (await api.retryConversations()))
    const off = onDraftReplaced('s_1', refilled)
    await comeBack()
    expect(text()).toBeUndefined()
    expect(refilled).toHaveBeenCalled()
    off()
  })

  it('keeps words that only an older message begins with', async () => {
    await show('water')
    elsewhere()
    vi.mocked(fetchTranscriptTail).mockResolvedValue({
      items: [
        message('water the beds'),
        { ...message('and the roses'), entry_id: 'e_10' },
      ],
      hasMore: false,
    } as never)
    await comeBack()
    await wait(5_000)
    expect(text()).toBe('water')
  })

  it('is empty also when another message went out after them', async () => {
    await show('water the beds')
    elsewhere()
    vi.mocked(fetchTranscriptTail).mockResolvedValue({
      items: [
        message('water the beds'),
        { ...message('and the roses'), entry_id: 'e_10' },
      ],
      hasMore: false,
    } as never)
    await comeBack()
    expect(text()).toBeUndefined()
  })

  it('is empty when they were read in the middle of a word', async () => {
    await show('water th')
    sentElsewhere('water the beds')
    await comeBack()
    expect(text()).toBeUndefined()
  })

  it('looks once more when the message is not there yet', async () => {
    await show('water the beds')
    elsewhere()
    await comeBack()
    expect(text()).toBe('water the beds')
    sentElsewhere('water the beds')
    await wait(2_000)
    expect(text()).toBeUndefined()
  })

  /** Another window of this browser wrote the next words, and saved them. */
  const otherWindow = (words: string) => {
    elsewhere(words)
    return act(async () =>
      api.heardDraft({
        id: 's_1',
        page: 'other-window',
        n: 1,
        // It opened after the last save from here, so it knows that one.
        since: Date.now(),
        heard: {},
        savedAt: Date.now(),
        text: words,
        files: [],
        over: { text: '', attachmentIds: [] },
      }),
    )
  }

  it('keeps the next words another window wrote while it looked', async () => {
    await show('water')
    sentElsewhere('water the beds')
    const answer = answersLater()
    await comeBack()
    await otherWindow('water')
    await answer(session())
    await wait(5_000)
    expect(text()).toBe('water')
  })

  it('keeps them also when they came while it read the messages', async () => {
    await show('water')
    elsewhere()
    let tell = (_page: unknown) => {}
    vi.mocked(fetchTranscriptTail).mockReturnValue(
      new Promise((resolve) => {
        tell = resolve as typeof tell
      }),
    )
    await comeBack()
    await otherWindow('water')
    await act(async () =>
      tell({ items: [message('water the beds')], hasMore: false }),
    )
    await wait(5_000)
    expect(text()).toBe('water')
  })

  it('keeps them when they came before it looked once more', async () => {
    await show('water')
    elsewhere()
    await comeBack()
    const answer = answersLater()
    await wait(2_000)
    await otherWindow('water')
    vi.mocked(fetchTranscriptTail).mockResolvedValue({
      items: [message('water the beds')],
      hasMore: false,
    } as never)
    await answer(session())
    await wait(5_000)
    expect(text()).toBe('water')
  })

  /** The chat is asked what it holds then. */
  const turnBegins = async () => {
    const [, handlers] =
      vi.mocked(subscribeSessionDirectory).mock.lastCall ?? []
    await act(async () =>
      handlers?.onStatusChanged?.({
        session_id: 's_1',
        status: 'working',
        previous_status: 'done',
        timestamp: 2,
      } as never),
    )
    await wait(2_000)
  }

  it('stays empty when it was cleared and closed before an old answer', async () => {
    await show('water')
    const old = answersLater()
    await turnBegins()
    await type('')
    elsewhere()
    await wait(600)
    await act(async () => close())
    await old(session('water'))
    await wait(5_000)
    expect(text() ?? '').toBe('')
  })

  it('keeps the next words of another window in a closed chat', async () => {
    await show('water')
    await type('water the beds')
    await wait(600)
    await act(async () => close())
    elsewhere()
    let tell = (_page: unknown) => {}
    vi.mocked(fetchTranscriptTail).mockReturnValue(
      new Promise((resolve) => {
        tell = resolve as typeof tell
      }),
    )
    await turnBegins()
    expect(fetchTranscriptTail).toHaveBeenCalled()
    await otherWindow('and the roses')
    await act(async () =>
      tell({ items: [message('water the beds')], hasMore: false }),
    )
    await wait(5_000)
    expect(text()).toBe('and the roses')
  })

  it('is empty also when an older answer fills it after the send', async () => {
    await show('water')
    const older = answersLater()
    await comeBack()
    sentElsewhere('water the beds')
    const empty = answersLater()
    await turnBegins()
    await older(session('water the beds'))
    expect(text()).toBe('water the beds')
    elsewhere()
    await empty(session())
    await wait(5_000)
    expect(text()).toBeUndefined()
  })

  it('keeps what a person wrote in it', async () => {
    await show('water the beds')
    await type('water the beds, and the roses')
    await wait(600)
    sentElsewhere('water the beds')
    await comeBack()
    await wait(5_000)
    expect(text()).toBe('water the beds, and the roses')
  })

  it('keeps a file that came in while it looked', async () => {
    await show('water the beds')
    elsewhere()
    let answer = (_page: unknown) => {}
    vi.mocked(fetchTranscriptTail).mockReturnValue(
      new Promise((resolve) => {
        answer = resolve as typeof answer
      }),
    )
    await comeBack()
    await act(async () => api.setDraftAttachments('s_1', [chip('plan')]))
    await wait(600)
    await act(async () =>
      answer({ items: [message('water the beds')], hasMore: false }),
    )
    expect(text()).toBe('water the beds')
    expect(files()).toEqual(['plan'])
  })
})
