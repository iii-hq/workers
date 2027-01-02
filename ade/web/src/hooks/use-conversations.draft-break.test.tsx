// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { getTurnStatus } from '@/lib/backend/harness-send'
import { onDraftReplaced, useDraftUnclear } from '@/lib/draft-replaced'
import { setConnectionGone } from '@/lib/engine-return'
import { getIiiClient } from '@/lib/iii-client'
import { reloadReady } from '@/lib/reload-hold'
import {
  fetchTranscript,
  fetchTranscriptTail,
  getSession,
  listSessions,
  setSessionDraft,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  setSessionDraft: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  fetchTranscript: vi.fn(),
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

/** What the session holds: its draft, and the messages, oldest first. */
let draft: string
let files: string[]
let messages: { id: string; text: string }[]
/** What waits there until the agent has a moment. */
let queue: { entry_id: string; channel?: string; text: string }[]
/** A send from here waits. */
let isUnclear: boolean
/** A save arrives, but its answer doesn't: or it does not even arrive. */
let losing: 'nothing' | 'answers' | 'saves'

const session = (): SessionMeta => ({
  session_id: 's_1',
  title: 'Garden',
  description: '',
  status: 'done',
  metadata: {},
  created_at: 1,
  updated_at: 1,
  message_count: 1,
  ...(draft ? { draft } : {}),
  ...(files.length > 0
    ? {
        draft_attachments: files.map((attachment_id) => ({
          attachment_id,
          name: attachment_id,
          mime: 'text/plain',
          size: 1,
          session_id: 's_1',
          sha256: 'made-up',
          created_at: 1,
        })),
      }
    : {}),
})
/** Another device sends its draft of the chat. */
const sendElsewhere = (text: string) => {
  messages.push({ id: `phone-${messages.length}`, text })
  draft = ''
}

function Probe() {
  api = useConversations(undefined, false, true)
  isUnclear = useDraftUnclear('s_1')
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
  await wait(4_000)
}
const open = () =>
  act(async () => {
    close = api.watchConversation('s_1')
  })

/** The session takes a moment to answer. */
const answersSlowly = () =>
  vi.mocked(getSession).mockImplementation(async () => {
    await new Promise((done) => setTimeout(done, 900))
    return session()
  })

/** The console opens, and the chat. */
async function start() {
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await open()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  localStorage.clear()
  draft = ''
  files = []
  messages = [{ id: 'old', text: 'What grows here?' }]
  queue = []
  losing = 'nothing'
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: typeof connect) => {
      connect = listener
      listener('connected')
      return () => {}
    },
    call: async (name: string) => {
      if (name !== 'harness::status') return null
      return {
        queued: queue.map(({ text, ...row }) => ({
          ...row,
          message: { role: 'user', content: [{ type: 'text', text }] },
        })),
      }
    },
  } as never)
  vi.mocked(listSessions).mockImplementation(async () => [session()])
  vi.mocked(getSession).mockImplementation(async () => session())
  vi.mocked(setSessionDraft).mockImplementation(async (_id, text, ids) => {
    if (losing !== 'saves') {
      draft = text ?? ''
      if (ids) files = ids
    }
    if (losing !== 'nothing') throw new Error('lost')
    return { draft, attachments: session().draft_attachments ?? [] } as never
  })
  vi.mocked(fetchTranscriptTail).mockImplementation(
    async (_id, { limit }) =>
      ({
        items: messages.slice(-limit).map(({ id, text }, n) => ({
          entry_id: id,
          message: {
            role: id.startsWith('agent') ? 'assistant' : 'user',
            content: [{ type: 'text', text }],
            timestamp: n + 1,
          },
        })),
        hasMore: messages.length > limit,
      }) as never,
  )
  off = onDraftReplaced('s_1', refilled)
})
afterEach(async () => {
  off()
  await act(async () => close())
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it.each(['open', 'closed'])(
  'drops a draft that another device sent in the break, %s',
  async (chat) => {
    await start()
    await type('water the beds')
    if (chat === 'closed') await act(async () => close())
    await goes()
    sendElsewhere('water the beds')
    await comes()
    expect(text()).toBe('')
    expect(draft).toBe('')
    expect(refilled).toHaveBeenCalled()
  },
)

it('drops one that was loaded and never touched', async () => {
  draft = 'water the beds'
  await start()
  await goes()
  sendElsewhere('water the beds')
  await comes()
  expect(text()).toBe('')
  expect(refilled).toHaveBeenCalled()
})

it('drops one that was sent long before the newest messages', async () => {
  await start()
  await type('water the beds')
  await goes()
  sendElsewhere('water the beds')
  for (let n = 0; n < 40; n++)
    messages.push({ id: `agent-${n}`, text: 'Done.' })
  await comes()
  expect(text()).toBe('')
})

it('drops one that was sent while the agent works, and waits there', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  queue = [{ entry_id: 'phone', channel: 'direct', text: 'water the beds' }]
  await comes()
  expect(text()).toBe('')
  expect(draft).toBe('')
})

it('takes no waiting notice for a message of a person', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  queue = [{ entry_id: 'n', channel: 'notification', text: 'water the beds' }]
  await comes()
  expect(text()).toBe('water the beds')
})

it('drops what was sent, also where the next draft is there already', async () => {
  await start()
  losing = 'answers'
  await type('water the beds')
  await goes()
  losing = 'nothing'
  sendElsewhere('water the beds')
  draft = 'buy seeds'
  await comes()
  expect(text()).toBe('buy seeds')
  expect(draft).toBe('buy seeds')
})

it('sees a draft that comes while it reads the messages', async () => {
  await start()
  await goes()
  losing = 'saves'
  await type('water the beds')
  losing = 'nothing'
  await act(async () => connect('connected'))
  await wait(4_000)
  await type('water the beds now')
  await goes()
  await type('water the beds now and then')
  draft = ''
  const read = vi.mocked(fetchTranscriptTail).getMockImplementation()
  vi.mocked(fetchTranscriptTail).mockImplementation(async (...input) => {
    draft = 'buy seeds'
    return read?.(...input) as never
  })
  await comes()
  expect(text()).toBe('buy seeds\n\nwater the beds now and then')
  expect(draft).toBe('buy seeds\n\nwater the beds now and then')
})

it('holds a send until it is clear what became of the draft', async () => {
  await start()
  await type('water the beds')
  await goes()
  expect(isUnclear).toBe(true)
  sendElsewhere('water the beds')
  answersSlowly()
  await act(async () => connect('connected'))
  await wait(300)
  expect(isUnclear).toBe(true)
  expect(text()).toBe('water the beds')
  await wait(4_000)
  expect(isUnclear).toBe(false)
  expect(text()).toBe('')
})

it('lets a person send again when it never gets clear', async () => {
  await start()
  await type('water the beds')
  await goes()
  vi.mocked(getSession).mockRejectedValue(new Error('not there'))
  await act(async () => connect('connected'))
  await wait(14_000)
  expect(isUnclear).toBe(true)
  expect(refilled).not.toHaveBeenCalled()
  await wait(2_000)
  expect(isUnclear).toBe(false)
  // The composer starts over, so an Enter it held does not send by itself.
  expect(refilled).toHaveBeenCalledOnce()
  expect(text()).toBe('water the beds')
  // It goes on asking.
  vi.mocked(getSession).mockImplementation(async () => session())
  sendElsewhere('water the beds')
  await wait(30_000)
  expect(text()).toBe('')
})

it('drops a sent draft from a chat that is opened in the break', async () => {
  draft = 'water the beds'
  await start()
  await act(async () => close())
  await goes()
  await open()
  sendElsewhere('water the beds')
  await comes()
  expect(text()).toBe('')
  expect(refilled).toHaveBeenCalled()
})

it('does not save over a draft that an empty chat from the old list hides', async () => {
  await start()
  await act(async () => close())
  await goes()
  draft = 'buy seeds'
  vi.mocked(listSessions).mockReturnValue(new Promise(() => {}))
  answersSlowly()
  await act(async () => connect('connected'))
  await open()
  await type('water the beds')
  await wait(4_000)
  expect(text()).toBe('buy seeds\n\nwater the beds')
  expect(draft).toBe('buy seeds\n\nwater the beds')
})

it('finds a message that is only written down a moment later', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  await act(async () => connect('connected'))
  await wait(1_000)
  sendElsewhere('water the beds')
  await wait(4_000)
  expect(text()).toBe('')
})

it('knows what a composer shows that nobody wrote in', async () => {
  await start()
  await goes()
  await comes()
  // The next list brings it, but the composer stays as it is.
  draft = 'buy seeds'
  await act(async () => connect('connected'))
  await wait(100)
  await goes()
  await comes()
  expect(text()).toBe('buy seeds')
  expect(refilled).toHaveBeenCalled()
})

it('goes on following the session in a chat nobody wrote in', async () => {
  draft = 'water the beds'
  await start()
  await goes()
  sendElsewhere('water the beds')
  await comes()
  draft = 'buy seeds'
  await goes()
  await comes()
  expect(text()).toBe('buy seeds')
  await type('water the beds')
  expect(draft).toBe('water the beds')
})

it('saves again what could not be saved after the break', async () => {
  await start()
  await goes()
  await type('water the beds')
  losing = 'saves'
  await act(async () => connect('connected'))
  await wait(500)
  losing = 'nothing'
  await wait(4_000)
  expect(draft).toBe('water the beds')
})

it('keeps one that was only emptied over there', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  await comes()
  expect(text()).toBe('water the beds')
})

it('does not bring back what was sent from here when emptying the draft was lost', async () => {
  await start()
  await type('water the beds')
  losing = 'saves'
  await type('')
  expect(draft).toBe('water the beds')
  await goes()
  losing = 'nothing'
  await comes()
  expect(text()).toBe('')
  expect(draft).toBe('')
  expect(refilled).not.toHaveBeenCalled()
})

it('saves nothing while the connection is gone, and once it is back', async () => {
  await start()
  await goes()
  await type('water the beds')
  expect(setSessionDraft).not.toHaveBeenCalled()
  await act(async () => connect('connected'))
  // A page that loads anew waits until it is saved.
  const ready = reloadReady()
  await wait(4_000)
  await ready
  expect(draft).toBe('water the beds')
  expect(setSessionDraft).toHaveBeenCalledOnce()
})

it('drops what arrived without its answer, and was sent from another device', async () => {
  await start()
  losing = 'answers'
  await type('water the beds')
  await goes()
  losing = 'nothing'
  sendElsewhere('water the beds')
  await comes()
  expect(text()).toBe('')
  expect(draft).toBe('')
})

it('keeps words that repeat a message from before the ones it had loaded', async () => {
  messages = [
    { id: 'early', text: 'continue' },
    ...Array.from({ length: 80 }, (_, n) => ({ id: `agent-${n}`, text: '…' })),
  ]
  await start()
  expect(
    api.conversations[0].messages.some(({ id }) => id.startsWith('early')),
  ).toBe(false)
  await type('continue')
  await goes()
  draft = ''
  for (let n = 80; n < 100; n++)
    messages.push({ id: `agent-${n}`, text: 'Done.' })
  await comes()
  expect(text()).toBe('continue')
})

it.each(['still waits', 'was taken in the break'])(
  'keeps words that repeat a message which %s',
  async (what) => {
    queue = [{ entry_id: 'waits', channel: 'direct', text: 'continue' }]
    await start()
    // The strip over the composer asks what waits.
    await act(async () => {
      await getTurnStatus(await getIiiClient(), 's_1')
    })
    await type('continue')
    await goes()
    draft = ''
    if (what !== 'still waits') {
      queue = []
      messages.push({ id: 'waits', text: 'continue' })
    }
    await comes()
    expect(text()).toBe('continue')
  },
)

it('keeps words when so much came in that nobody can tell', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  for (let n = 0; n < 230; n++)
    messages.push({ id: `agent-${n}`, text: 'Done.' })
  await comes()
  expect(text()).toBe('water the beds')
})

/** The chat is left and opened again: its composer says what it shows. */
const reopen = async () => {
  await act(async () => close())
  await wait(1_000)
  await open()
  await act(async () => api.setDraftText('s_1', text()))
  await wait(4_000)
}

it('never saves a copy it kept over what another device wrote since', async () => {
  draft = 'water the'
  await start()
  await goes()
  // Over there it became another text, and that was sent.
  sendElsewhere('only the roses')
  await comes()
  expect(text()).toBe('water the')
  draft = 'cut the hedge'
  await reopen()
  expect(draft).toBe('cut the hedge')
  expect(text()).toBe('cut the hedge')
  expect(setSessionDraft).not.toHaveBeenCalled()
})

it('nor after the next break', async () => {
  draft = 'water the'
  await start()
  await goes()
  draft = ''
  await comes()
  expect(text()).toBe('water the')
  await goes()
  draft = 'cut the hedge'
  await comes()
  expect(draft).toBe('cut the hedge')
  expect(text()).toBe('cut the hedge')
  expect(setSessionDraft).not.toHaveBeenCalled()
})

it.each([
  ['continue', 'continue'],
  ['send now here', 'send nowhere'],
])(
  'keeps a copy of "%s" in the box when the window is focused',
  async (words, said) => {
    messages.push({ id: 'older', text: said })
    draft = words
    await start()
    await goes()
    draft = ''
    await comes()
    expect(text()).toBe(words)
    await act(async () => void window.dispatchEvent(new Event('focus')))
    await wait(4_000)
    expect(text()).toBe(words)
  },
)

it('lets nothing else empty a box while its draft is compared', async () => {
  messages.push({ id: 'older', text: 'continue' })
  draft = 'continue'
  await start()
  await goes()
  draft = ''
  answersSlowly()
  await act(async () => connect('connected'))
  // A new title, for example: the session is read for its time then.
  await act(async () =>
    vi
      .mocked(subscribeSessionDirectory)
      .mock.calls.at(-1)?.[1]
      .onMetaUpdated?.({
        session_id: 's_1',
        title: 'Garden',
        description: '',
        metadata: {},
        timestamp: 5,
      } as never),
  )
  await wait(8_000)
  expect(text()).toBe('continue')
})

it('shows a file from elsewhere also when its bytes come before the comparison', async () => {
  await start()
  await goes()
  files = ['plan']
  answersSlowly()
  await act(async () => connect('connected'))
  await wait(100)
  const listed = api.getDraftAttachments('s_1') ?? []
  await act(async () =>
    api.setDraftAttachments(
      's_1',
      listed.map((chip) => ({ ...chip, file: new File(['x'], 'plan') })),
      { reason: 'hydrate' },
    ),
  )
  await wait(6_000)
  expect(api.getDraftAttachments('s_1')).toHaveLength(1)
  expect(refilled).toHaveBeenCalled()
})

it('saves the files that stayed with the words when somebody writes on', async () => {
  draft = 'water the beds'
  files = ['plan']
  await start()
  await goes()
  draft = ''
  files = []
  await comes()
  expect(text()).toBe('water the beds')
  await type('water the beds today')
  expect(draft).toBe('water the beds today')
  expect(files).toEqual(['plan'])
})

it('leaves a file from another device in the draft when words that stayed are changed', async () => {
  draft = 'water the beds'
  files = ['plan']
  await start()
  await goes()
  draft = ''
  files = []
  await comes()
  await act(async () => void window.dispatchEvent(new Event('focus')))
  await wait(1_000)
  files = ['photo']
  await type('water the beds today')
  await wait(1_000)
  expect(draft).toBe('water the beds today')
  expect([...files].sort()).toEqual(['photo', 'plan'])
})

it('takes no file out of a draft it could not read, with words that stayed', async () => {
  draft = 'water the beds'
  await start()
  await goes()
  draft = ''
  await comes()
  files = ['photo']
  vi.mocked(getSession).mockRejectedValue(new Error('not there'))
  await type('water the beds today')
  expect(draft).toBe('water the beds today')
  expect(files).toEqual(['photo'])
})

it('does not put words that stayed into the next draft once they were sent', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  await comes()
  expect(text()).toBe('water the beds')
  await goes()
  sendElsewhere('water the beds')
  draft = 'buy seeds'
  await comes()
  expect(text()).toBe('buy seeds')
  expect(draft).toBe('buy seeds')
})

it('looks before the next key when emptying the draft got no answer', async () => {
  await start()
  await type('water the beds')
  losing = 'answers'
  await type('')
  losing = 'nothing'
  // No break: another device writes the next one.
  draft = 'buy seeds'
  await act(async () => void window.dispatchEvent(new Event('focus')))
  await wait(1_000)
  await type(`${text()} and soil`)
  expect(draft).toBe('buy seeds and soil')
})

it('has both when words written here were kept and another device wrote more', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  await comes()
  expect(text()).toBe('water the beds')
  draft = 'cut the hedge'
  await reopen()
  for (const words of ['water the beds', 'cut the hedge']) {
    expect(text()).toContain(words)
    expect(draft).toContain(words)
  }
})

it('does not save words it kept when the window loses the focus', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  await comes()
  await reopen()
  expect(text()).toBe('water the beds')
  expect(draft).toBe('')
  draft = 'cut the hedge'
  await act(async () => void window.dispatchEvent(new Event('blur')))
  await act(async () => void window.dispatchEvent(new Event('pagehide')))
  await wait(4_000)
  expect(draft).toBe('cut the hedge')
})

it('keeps such words in a closed chat, also when an older message has them', async () => {
  messages.push({ id: 'older', text: 'continue' })
  await start()
  await type('continue')
  await goes()
  draft = ''
  await comes()
  await act(async () => close())
  await act(async () =>
    vi
      .mocked(subscribeSessionDirectory)
      .mock.calls.at(-1)?.[1]
      .onMetaUpdated?.({
        session_id: 's_1',
        title: 'Garden',
        description: '',
        metadata: {},
        timestamp: 5,
      } as never),
  )
  await wait(4_000)
  expect(text()).toBe('continue')
})

it('does not save them after the next break when they were sent meanwhile', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  await comes()
  await goes()
  sendElsewhere('water the beds')
  await comes()
  expect(text()).toBe('')
  expect(draft).toBe('')
})

it('saves a copy it kept once somebody wrote in it, whatever they changed', async () => {
  draft = 'water the beds'
  await start()
  await goes()
  draft = ''
  await comes()
  await act(async () => api.setDraftText('s_1', 'water the beds!'))
  await type('water the beds')
  expect(draft).toBe('water the beds')
})

it('saves words it kept when somebody writes on', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = ''
  await comes()
  expect(draft).toBe('')
  await type('water the beds today')
  expect(draft).toBe('water the beds today')
})

it('keeps words that only repeat an older message', async () => {
  messages.push({ id: 'older', text: 'continue' })
  await start()
  losing = 'answers'
  await type('continue')
  await goes()
  losing = 'nothing'
  draft = ''
  await comes()
  expect(text()).toBe('continue')
  expect(draft).toBe('continue')
})

it('joins what both devices wrote in the break', async () => {
  await start()
  await goes()
  await type('water the beds')
  draft = 'buy seeds'
  await comes()
  expect(text()).toBe('buy seeds\n\nwater the beds')
  expect(draft).toBe('buy seeds\n\nwater the beds')
  expect(refilled).toHaveBeenCalledOnce()
})

it('joins what is written on while the session is asked', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = 'please water the beds'
  answersSlowly()
  await act(async () => connect('connected'))
  await act(async () => api.setDraftText('s_1', 'water the beds tomorrow'))
  await wait(4_000)
  expect(text()).toBe('please water the beds tomorrow')
  expect(draft).toBe('please water the beds tomorrow')
})

it('is not kept from it by a caret that moves', async () => {
  await start()
  await type('water the beds')
  await goes()
  sendElsewhere('water the beds')
  answersSlowly()
  await act(async () => connect('connected'))
  // The editor reports its text on every click.
  await act(async () => api.setDraftText('s_1', 'water the beds'))
  await wait(4_000)
  expect(text()).toBe('')
  expect(draft).toBe('')
})

it('leaves a composer alone where nothing changed', async () => {
  await start()
  await type('water the beds')
  await goes()
  await comes()
  expect(refilled).not.toHaveBeenCalled()
  expect(setSessionDraft).toHaveBeenCalledOnce()
  expect(fetchTranscriptTail).toHaveBeenCalledTimes(2)
})

it('asks again when the session does not answer, and saves nothing until then', async () => {
  await start()
  await type('water the beds')
  await goes()
  draft = 'buy seeds'
  vi.mocked(getSession).mockRejectedValue(new Error('not there yet'))
  await comes()
  await type('water the beds')
  expect(draft).toBe('buy seeds')
  vi.mocked(getSession).mockImplementation(async () => session())
  await wait(10_000)
  expect(text()).toBe('buy seeds')
})

it('remembers over a second break what was there before the first', async () => {
  await start()
  await type('water the beds')
  await goes()
  sendElsewhere('water the beds')
  vi.mocked(getSession).mockRejectedValue(new Error('gone again'))
  await act(async () => connect('connected'))
  await goes()
  vi.mocked(getSession).mockImplementation(async () => session())
  await comes()
  expect(text()).toBe('')
})

it('shows no change of a chat that nobody can save', async () => {
  await start()
  const title = () => api.conversations.find((c) => c.id === 's_1')?.title
  setConnectionGone(true)
  await act(async () => api.rename('s_1', 'Orchard'))
  expect(title()).toBe('Garden')
  const details = {
    title: 'Orchard',
    description: '',
    agentKeepsIt: false,
    projectId: 'none',
  }
  await expect(api.saveDetails('s_1', details)).rejects.toMatchObject({
    code: 'NOT_CONNECTED',
  })
  expect(title()).toBe('Garden')
  setConnectionGone(false)
})

it('keeps a draft of a closed chat that only repeats an old message', async () => {
  messages.push({ id: 'older', text: 'continue' })
  await start()
  await type('continue')
  await act(async () => close())
  await goes()
  draft = ''
  await comes()
  expect(text()).toBe('continue')
})

it('knows its own save again whose answer comes while it looks', async () => {
  await start()
  await type('water the beds')
  let answer = () => {}
  vi.mocked(setSessionDraft).mockImplementationOnce(async (_id, words) => {
    draft = words ?? ''
    await new Promise<void>((resolve) => (answer = resolve))
    return { draft, attachments: session().draft_attachments ?? [] } as never
  })
  await type('water the beds now')
  await goes()
  // Another device goes on from what was saved.
  draft = 'buy seeds'
  await act(async () => connect('connected'))
  await act(async () => answer())
  await wait(4_000)
  expect(text()).toBe('buy seeds')
  expect(draft).toBe('buy seeds')
})

it('knows its own save again whose answer comes only after three seconds', async () => {
  await start()
  await type('water the beds')
  let answer = () => {}
  vi.mocked(setSessionDraft).mockImplementationOnce(async (_id, words) => {
    draft = words ?? ''
    await new Promise<void>((resolve) => (answer = resolve))
    return { draft, attachments: session().draft_attachments ?? [] } as never
  })
  await type('water the beds now')
  await goes()
  await type('water the roses now')
  answersSlowly()
  await act(async () => connect('connected'))
  // It has stopped waiting and reads the session.
  await wait(3_100)
  await act(async () => answer())
  await wait(8_000)
  expect(text()).toBe('water the roses now')
  expect(draft).toBe('water the roses now')
})

it('lets a save that waited go out only once it is clear what the session holds', async () => {
  await start()
  let giveUp = () => {}
  vi.mocked(setSessionDraft).mockImplementationOnce(
    () =>
      new Promise((_, reject) => {
        giveUp = () => reject(new Error('lost'))
      }),
  )
  await type('water')
  // It waits behind the first one.
  await type('water the beds')
  await goes()
  draft = 'buy seeds'
  await act(async () => connect('connected'))
  await act(async () => giveUp())
  await wait(8_000)
  // Alone it would have gone out over the other device's words.
  const sent = vi.mocked(setSessionDraft).mock.calls.map(([, words]) => words)
  expect(sent).not.toContain('water the beds')
  expect(text()).toContain('buy seeds')
  expect(text()).toContain('water the beds')
})

it('lets no save from before the break go out over a later one', async () => {
  await start()
  let giveUp = () => {}
  vi.mocked(setSessionDraft).mockImplementationOnce(
    () =>
      new Promise((_, reject) => {
        giveUp = () => reject(new Error('lost'))
      }),
  )
  await type('water')
  // It waits behind the first one.
  await type('water the beds')
  await goes()
  await type('water the beds now')
  await comes()
  // It waits for the old save first, and looks twice whether it was sent.
  await wait(4_000)
  expect(draft).toBe('water the beds now')
  await act(async () => giveUp())
  await wait(1_000)
  expect(draft).toBe('water the beds now')
})

it('keeps a file that is not stored yet', async () => {
  await start()
  await type('water the beds')
  await act(async () =>
    api.setDraftAttachments('s_1', [
      { id: 'chip', name: 'plan.txt', type: 'text/plain', size: 1 },
    ]),
  )
  await wait(600)
  await goes()
  draft = 'buy seeds'
  await comes()
  expect(text()).toBe('buy seeds')
  expect(api.getDraftAttachments('s_1')?.map((a) => a.id)).toEqual(['chip'])
})

// Last: the page remembers that such a server reads no tail.
it.each([
  ['cannot read the messages', 'broken'],
  ['cannot read only the newest messages', 'function_not_found'],
])('does not wait forever for a server that %s', async (_name, code) => {
  await start()
  await type('water the beds')
  await goes()
  await type('water the beds now')
  draft = ''
  const gone = Object.assign(new Error(code), { code })
  vi.mocked(fetchTranscriptTail).mockRejectedValue(gone)
  if (code === 'broken') vi.mocked(fetchTranscript).mockRejectedValue(gone)
  else vi.mocked(fetchTranscript).mockResolvedValue([])
  await act(async () => connect('connected'))
  await wait(20_000)
  expect(draft).toBe('water the beds now')
})

it('moves a local file with its sentence when both devices wrote during a break', async () => {
  await start()
  await goes()
  await act(async () => {
    api.setDraftAttachments('s_1', [
      {
        id: 'plan',
        attachmentId: 'plan',
        name: 'plan',
        type: 'text/plain',
        size: 1,
      },
    ])
    api.setDraftText('s_1', 'see  here', new Map([['plan', 4]]))
  })
  draft = 'first'
  await comes()
  expect(text()).toBe('first\n\nsee  here')
  expect(api.getDraftAttachments('s_1')?.[0]?.offset).toBe(11)
  expect(draft).toBe('first\n\nsee @attachment(id="plan") here')
})

it('keeps the other device’s file in its sentence when that stands in the words from here', async () => {
  await start()
  await goes()
  await type('Anna: see  here')
  draft = 'see @attachment(id="plan") here'
  files = ['plan']
  await comes()
  expect(text()).toBe('Anna: see  here')
  expect(api.getDraftAttachments('s_1')?.[0]?.offset).toBe(10)
  expect(draft).toBe('Anna: see @attachment(id="plan") here')
})

it('holds a save that is due in the moment the connection goes', async () => {
  await start()
  await type('water the beds')
  vi.mocked(setSessionDraft).mockClear()
  await act(async () => {
    api.setDraftText('s_1', 'water the beds now')
    connect('disconnected')
    // Due before the page has drawn the break.
    vi.advanceTimersByTime(600)
  })
  expect(setSessionDraft).not.toHaveBeenCalled()
  draft = 'buy seeds'
  await comes()
  expect(text()).toContain('buy seeds')
  expect(text()).toContain('now')
  expect(draft).toBe(text())
})

it('compares the draft after a break that the page never drew', async () => {
  await start()
  await type('water the beds')
  draft = 'buy seeds'
  await act(async () => {
    connect('disconnected')
    connect('connected')
  })
  await wait(4_000)
  expect(text()).toBe('buy seeds')
  await type('buy seeds today')
  expect(draft).toBe('buy seeds today')
})

const offsets = () => api.getDraftAttachments('s_1')?.map((a) => a.offset)

it('follows a file that another device only moved in the words', async () => {
  draft = 'see @attachment(id="plan") here'
  files = ['plan']
  await start()
  await goes()
  draft = 'see  here @attachment(id="plan")'
  await comes()
  expect(text()).toBe('see  here ')
  expect(offsets()).toEqual([10])
  expect(refilled).toHaveBeenCalled()
  await type('see  here  now')
  expect(draft).toBe('see  here @attachment(id="plan") now')
})

it('leaves the composer alone when nothing was moved', async () => {
  draft = 'see @attachment(id="plan") here'
  files = ['plan']
  await start()
  await goes()
  await comes()
  expect(offsets()).toEqual([4])
  expect(refilled).not.toHaveBeenCalled()
})

it('does not bring back a file that was taken out here when both wrote', async () => {
  draft = 'water'
  files = ['plan']
  await start()
  await goes()
  await act(async () => {
    api.setDraftAttachments('s_1', [])
    api.setDraftText('s_1', 'water today')
  })
  draft = 'buy seeds'
  files = ['plan', 'photo']
  await comes()
  expect(text()).toBe('buy seeds\n\nwater today')
  // What the other device added meanwhile stays.
  expect(api.getDraftAttachments('s_1')?.map((a) => a.attachmentId)).toEqual([
    'photo',
  ])
  expect(files).toEqual(['photo'])
})
