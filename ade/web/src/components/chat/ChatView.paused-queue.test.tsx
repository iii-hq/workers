// @vitest-environment jsdom
import type { LexicalEditor } from 'lexical'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation, Message } from '@/types/chat'

/**
 * Messages the harness holds after a restart (`queued[].held`): they stay in
 * the strip of an idle chat, paused, until the person resumes them.
 */

const mocks = vi.hoisted(() => ({
  draft: '',
  saved: [] as string[],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => mocks.draft,
    setDraftText: (_id: string, text: string) => {
      mocks.draft = text
    },
    getDraftAttachments: () => undefined,
    saveDraftNow: async (_id: string, next?: { text: string }) => {
      mocks.saved.push(next?.text ?? mocks.draft)
      return true
    },
    setDraftAttachments: () => {},
    settleUnsentMessage: () => {},
  }),
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: ({ queue }: { queue?: ReactNode }) => queue ?? null,
}))

import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { saveFollowUp } from '@/lib/follow-up'
import { ChatView } from './ChatView'
import { loadEditorText } from './LexicalShell'
import { testClock } from './test-clock'

type Row = {
  id: string
  text: string
  held?: true
  unconfirmed?: boolean
  plain?: boolean
  canHold?: boolean
  channel?: string
  afterTurn?: boolean
  follows?: boolean
}

let root: Root
let host: HTMLDivElement
let said: Message[]
/** What the harness answers a reading of the queue with; `null` refuses it. */
let queue: Row[] | null
let ring: () => void
let count = 0
const listQueued = vi.fn()
const queueMessage = vi.fn()
const removeQueued = vi.fn()
const resumeQueued = vi.fn()
const editQueued = vi.fn()
const sendQueued = vi.fn()
const sendCompactCommand = vi.fn()
const abortRun = vi.fn()
const stopAndHold = vi.fn()
const resumeState = vi.fn()
const resumeTurn = vi.fn()
/** What a harness can do that only some tests need. */
let can: Partial<ChatBackend> = {}
const noop = () => {}

// Another test's Stop is long ago.
const clock = testClock()
beforeEach(() => {
  clock.later(60_000)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Lexical measures the caret; jsdom has no layout.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  mocks.draft = ''
  said = []
  queue = []
  ring = noop
  count += 1
  can = {}
  listQueued.mockReset().mockImplementation(async () => {
    if (!queue) throw new Error('connection lost')
    return queue
  })
  queueMessage.mockReset().mockResolvedValue(undefined)
  removeQueued.mockReset().mockResolvedValue(true)
  resumeQueued.mockReset().mockResolvedValue(1)
  editQueued.mockReset().mockResolvedValue(true)
  sendQueued.mockReset().mockResolvedValue('joined')
  sendCompactCommand.mockReset().mockResolvedValue({ queued: true })
  abortRun.mockReset().mockResolvedValue(undefined)
  stopAndHold.mockReset().mockResolvedValue(true)
  resumeState
    .mockReset()
    .mockResolvedValue({ how: 'continue', turnId: 't-1', untilMs: null })
  resumeTurn.mockReset().mockResolvedValue(undefined)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  setChatCapabilitiesForTests(null)
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const onQueuedMessage = (_id: string, listener: () => void) => {
  ring = listener
  return noop
}
const pass = (ms = 0) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

async function show(
  status: 'idle' | 'working',
  more: Partial<Conversation> = {},
) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{
            id: 's-1',
            title: 'Chat',
            model: 'openai::gpt-6-astra',
            started: true,
            hydrated: true,
            status,
            messages: [],
            createdAt: 1,
            updatedAt: 2,
            ...more,
          }}
          backend={
            {
              id: 'mock',
              queueMessage,
              hasMessage: async () => undefined,
              stream: async function* () {},
              listQueued,
              removeQueued,
              resumeQueued,
              editQueued,
              sendQueued,
              sendCompactCommand,
              abortRun,
              stopAndHold,
              resumeState,
              resumeTurn,
              onQueuedMessage,
              ...can,
            } as unknown as ChatBackend
          }
          modelOptions={[{ id: 'openai::gpt-6-astra', label: 'Astra' }]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={(_id, message) => said.push(message)}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
  await pass()
}

const strip = () =>
  host.querySelector<HTMLElement>('[aria-label="queued messages"]')
const rows = () =>
  [...(strip()?.querySelectorAll('[data-queued-bubble]') ?? [])].map(
    (bubble) => bubble.textContent,
  )
const resume = () =>
  [...(strip()?.querySelectorAll('button') ?? [])].find(
    (button) => button.textContent === 'Resume',
  )
const click = async (target: HTMLElement | null | undefined) => {
  if (!target) throw new Error('nothing to click')
  clock.later(500)
  await act(async () => target.click())
  await pass()
}
const words = (role: Message['role']) =>
  said
    .filter((m) => m.role === role)
    .map((m) => ('content' in m ? m.content : ''))
const plums = (more: Partial<Row> = {}): Row => ({
  id: `e_idem_plums-${count}`,
  text: 'And the plums',
  ...more,
})
async function write(text: string) {
  const { __lexicalEditor } = host.querySelector(
    '[contenteditable="true"]',
  ) as unknown as { __lexicalEditor: LexicalEditor }
  // Lexical does not report the first change of an editor nobody wrote in.
  await act(async () => loadEditorText(__lexicalEditor, text))
  await act(async () => loadEditorText(__lexicalEditor, text))
  await pass()
}
const press = async (key: string, keyCode: number) => {
  await act(async () => {
    host.querySelector('[contenteditable="true"]')?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        code: key,
        keyCode,
        bubbles: true,
        cancelable: true,
      }),
    )
  })
  await pass()
}
const enter = () => press('Enter', 13)
/** The person writes `text` while the agent works; the row the harness has. */
async function queueDraft(text: string): Promise<Row> {
  await show('working')
  await write(text)
  await click(
    host.querySelector<HTMLElement>(
      '[aria-label="queue message"], [aria-label="steer message"]',
    ),
  )
  const { messageId } = queueMessage.mock.calls.at(-1)?.[2] ?? {}
  return { id: `e_idem_${messageId}`, text }
}

it('an idle chat shows what a restart held, paused, with Resume', async () => {
  queue = [
    plums({ held: true }),
    { id: 'e_x', text: 'not held' },
    { id: 'e_y', text: 'a notice', held: true, channel: 'notification' },
  ]
  await show('idle')
  expect(rows()).toEqual(['And the plums'])
  expect(strip()?.textContent).toContain('Paused')
  expect(resume()?.disabled).toBe(false)
  expect(listQueued).toHaveBeenCalledOnce()
})

it('an idle chat reads the queue again when the harness says so', async () => {
  await show('idle')
  expect(strip()).toBeNull()
  queue = [plums({ held: true })]
  await act(async () => ring())
  await pass()
  expect(rows()).toEqual(['And the plums'])
})

it('Resume asks the harness once', async () => {
  queue = [plums({ held: true })]
  let answer: (resumed: number) => void = noop
  resumeQueued.mockReturnValue(
    new Promise<number>((resolve) => {
      answer = resolve
    }),
  )
  await show('idle')
  await click(resume())
  expect(resume()?.disabled).toBe(true)
  await act(async () => resume()?.click())
  expect(resumeQueued).toHaveBeenCalledExactlyOnceWith('s-1')
  queue = []
  await act(async () => answer(1))
  await pass()
  expect(strip()).toBeNull()
  expect(said).toEqual([])
})

it('a Resume whose answer was lost claims no failure and reads the queue again', async () => {
  queue = [plums({ held: true })]
  resumeQueued.mockImplementation(async () => {
    queue = []
    throw Object.assign(new Error('the connection was lost'), {
      code: 'TIMEOUT',
    })
  })
  await show('idle')
  await click(resume())
  expect(words('system')).toEqual([])
  expect(strip()).toBeNull()
})

it('a Resume that failed says so and leaves the messages', async () => {
  queue = [plums({ held: true })]
  resumeQueued.mockRejectedValue(new Error('timed out'))
  await show('idle')
  await click(resume())
  expect(words('system')).toEqual([expect.stringContaining('could not resume')])
  expect(rows()).toEqual(['And the plums'])
  expect(resume()?.disabled).toBe(false)
})

it('a message held after a restart is not shown as sent', async () => {
  const row = await queueDraft('And the plums')
  queue = [{ ...row, held: true }]
  await show('idle')
  expect(rows()).toEqual(['And the plums'])
  expect(strip()?.textContent).toContain('Paused')
  expect(words('user')).toEqual([])
  await pass(60_000)
  expect(words('user')).toEqual([])
})

it('a held message is shown as sent once, after Resume', async () => {
  const row = await queueDraft('And the plums')
  queue = [{ ...row, held: true }]
  await show('idle')
  let fail: (error: Error) => void = noop
  resumeQueued.mockReturnValueOnce(
    new Promise<number>((_resolve, reject) => {
      fail = reject
    }),
  )
  await click(resume())
  // Released, but the turn does not start: the harness holds it again.
  queue = [row]
  await act(async () => ring())
  await pass()
  expect(words('user')).toEqual([])
  queue = [{ ...row, held: true }]
  await act(async () => ring())
  await act(async () => fail(new Error('no model')))
  await pass()
  expect(words('user')).toEqual([])
  expect(rows()).toEqual(['And the plums'])
  queue = []
  await click(resume())
  expect(words('user')).toEqual(['And the plums'])
  expect(strip()).toBeNull()
})

it('a held message taken out on another device is not shown as sent', async () => {
  const row = await queueDraft('And the plums')
  queue = [{ ...row, held: true }]
  await show('idle')
  queue = []
  await act(async () => ring())
  await pass()
  expect(strip()).toBeNull()
  expect(words('user')).toEqual([])
})

it('a message that is not held is shown as sent, once the queue is read', async () => {
  const row = await queueDraft('And the plums')
  let answer: (rows: Row[]) => void = noop
  listQueued.mockReturnValue(
    new Promise<Row[]>((resolve) => {
      answer = resolve
    }),
  )
  await show('idle')
  expect(rows()).toEqual(['And the plums'])
  expect(words('user')).toEqual([])
  // As an older harness answers: no `held`.
  await act(async () => answer([row]))
  await pass()
  expect(strip()).toBeNull()
  expect(words('user')).toEqual(['And the plums'])
})

it('an older harness: an idle chat shows no queue', async () => {
  queue = [plums()]
  await show('working')
  expect(rows()).toEqual(['And the plums'])
  expect(strip()?.textContent).not.toContain('Paused')
  expect(resume()).toBeUndefined()
  await show('idle')
  expect(strip()).toBeNull()
})

it('a queue nobody can read is asked for a few times, and nothing counts as sent', async () => {
  await queueDraft('And the plums')
  queue = null
  listQueued.mockClear()
  await show('idle')
  expect(rows()).toEqual(['And the plums'])
  await pass(600_000)
  expect(listQueued).toHaveBeenCalledTimes(5)
  expect(words('user')).toEqual([])
  expect(rows()).toEqual(['And the plums'])
  // The harness is back, and had delivered it.
  queue = []
  await act(async () => ring())
  await pass()
  expect(words('user')).toEqual(['And the plums'])
  expect(strip()).toBeNull()
})

it('an outage that ends gets the full number of tries', async () => {
  await queueDraft('And the plums')
  queue = null
  await show('idle')
  await pass(7_500)
  listQueued.mockClear()
  await act(async () => ring())
  await pass(14_500)
  expect(words('user')).toEqual([])
  expect(listQueued).toHaveBeenCalledTimes(4)
})

it('a released message stays in the strip until its turn takes it', async () => {
  const second = await queueDraft('The pears')
  queue = [plums(), second].map((row) => ({ ...row, held: true }))
  await show('idle')
  // A harness that takes one message per turn.
  queue = [second]
  await click(resume())
  expect(rows()).toEqual(['The pears'])
  expect(words('user')).toEqual([])
  expect(strip()?.textContent).not.toContain('Paused')
  await show('working')
  expect(rows()).toEqual(['The pears'])
})

it('held messages stay in place from an idle chat to a running one', async () => {
  queue = [plums({ held: true })]
  await show('idle')
  listQueued.mockReturnValue(new Promise(noop))
  await show('working')
  expect(rows()).toEqual(['And the plums'])
  expect(resume()).toBeDefined()
  await show('idle')
  expect(rows()).toEqual(['And the plums'])
})

it('Stop takes back what waits, not what is held', async () => {
  const held = await queueDraft('And the plums')
  queue = [
    { ...held, held: true },
    { id: `e_idem_pears-${count}`, text: 'The pears', held: true },
    { id: `e_idem_figs-${count}`, text: 'The figs' },
  ]
  await act(async () => ring())
  await pass()
  mocks.draft = ''
  mocks.saved = []
  await click(host.querySelector<HTMLElement>('[aria-label="stop generating"]'))
  expect(removeQueued).toHaveBeenCalledExactlyOnceWith(
    's-1',
    `e_idem_figs-${count}`,
  )
  expect(mocks.draft).toBe('The figs')
  expect(new Set(mocks.saved)).toEqual(new Set(['The figs']))
  expect(words('user')).toEqual([])
  queue = queue.slice(0, 2)
  await show('idle')
  expect(rows()).toEqual(['And the plums', 'The pears'])
  expect(words('user')).toEqual([])
})

it('a Stop that has to read the queue leaves the held ones there too', async () => {
  queue = null
  await show('working')
  queue = [plums({ held: true })]
  await click(host.querySelector<HTMLElement>('[aria-label="stop generating"]'))
  expect(abortRun).toHaveBeenCalledOnce()
  expect(removeQueued).not.toHaveBeenCalled()
})

it('what is written now stands behind what was held, once', async () => {
  const held = [
    plums({ held: true }),
    { id: `e_idem_pears-${count}`, text: 'The pears', held: true as const },
  ]
  queue = held
  await show('idle')
  const fresh = await queueDraft('The figs')
  const order = ['And the plums', 'The pears', 'The figs']
  expect(rows()).toEqual(order)
  // The harness released them with it.
  queue = [...held.map(({ id, text }) => ({ id, text })), fresh]
  await act(async () => ring())
  await pass()
  expect(rows()).toEqual(order)
  expect(resume()).toBeUndefined()
})

it('a message sent into an idle chat leaves the held ones to the harness', async () => {
  const own = await queueDraft('And the plums')
  queue = [
    { ...own, held: true },
    { id: `e_idem_pears-${count}`, text: 'The pears', held: true },
  ]
  await show('idle')
  await write('The figs')
  await click(host.querySelector<HTMLElement>('[aria-label="send message"]'))
  expect(words('user')).toEqual(['The figs'])
  expect(rows()).toEqual(['And the plums', 'The pears'])
  // The harness delivered them ahead of it: the transcript has them now.
  queue = []
  await show('working', {
    messages: [{ ...own, role: 'user', content: own.text, createdAt: 1 }],
  })
  await act(async () => ring())
  await pass()
  expect(strip()).toBeNull()
  expect(words('user')).toEqual(['The figs'])
})

it('a paused message can be edited away while the chat is idle', async () => {
  const row = await queueDraft('And the plums')
  queue = [{ ...row, held: true }]
  await show('idle')
  await click(strip()?.querySelector<HTMLElement>('[aria-label="Edit"]'))
  expect(removeQueued).not.toHaveBeenCalled()
  await write('')
  queue = []
  await enter()
  expect(removeQueued).toHaveBeenCalledExactlyOnceWith('s-1', row.id)
  expect(strip()).toBeNull()
  expect(words('user')).toEqual([])
})

it.each([
  ['Remove', false],
  ['an edit that empties it', true],
])(
  'a read from before %s does not bring a paused message back',
  async (_how, edits) => {
    const row = await queueDraft('And the plums')
    queue = [{ ...row, held: true }]
    await show('idle')
    if (edits) {
      await click(strip()?.querySelector<HTMLElement>('[aria-label="Edit"]'))
      await write('')
    }
    // Asked before the message is out, answered after it.
    let answer: (rows: Row[]) => void = noop
    const before = queue
    listQueued.mockReturnValueOnce(
      new Promise<Row[]>((resolve) => {
        answer = resolve
      }),
    )
    await act(async () => ring())
    queue = []
    if (edits) await enter()
    else {
      await click(
        strip()?.querySelector<HTMLElement>('[aria-label="Remove from queue"]'),
      )
    }
    await act(async () => answer(before))
    await pass()
    expect(removeQueued).toHaveBeenCalledExactlyOnceWith('s-1', row.id)
    expect(strip()).toBeNull()
  },
)

it('a read-only chat has no Resume', async () => {
  queue = [plums({ held: true })]
  await show('idle', { sessionMetadata: { read_only: true } })
  expect(host.textContent).not.toContain('Resume')
  expect(listQueued).not.toHaveBeenCalled()
})

it('a chat that has no session yet asks nothing', async () => {
  await show('idle', { draft: true, started: false })
  await pass(60_000)
  expect(listQueued).not.toHaveBeenCalled()
})

describe('an edit of a paused message', () => {
  const edit = async (more: Partial<Row> = {}) => {
    const row = await queueDraft('And the plums')
    queue = [
      { ...row, held: true, ...more },
      { id: `e_idem_pears-${count}`, text: 'The pears', held: true },
    ]
    await show('idle')
    await click(strip()?.querySelector<HTMLElement>('[aria-label="Edit"]'))
    queueMessage.mockClear()
    return row
  }

  it('is saved in its place and sends nothing', async () => {
    const row = await edit()
    await write('And the red plums')
    queue = queue?.map((r) =>
      r.id === row.id ? { ...r, text: 'And the red plums' } : r,
    ) as Row[]
    await enter()
    expect(editQueued).toHaveBeenCalledExactlyOnceWith(
      's-1',
      row.id,
      'And the red plums',
    )
    expect(removeQueued).not.toHaveBeenCalled()
    expect(queueMessage).not.toHaveBeenCalled()
    expect(rows()).toEqual(['And the red plums', 'The pears'])
    expect(resume()?.disabled).toBe(false)
  })

  it('works after a reload too, when text is all there is to it', async () => {
    queue = [
      plums({ held: true, plain: true }),
      { id: `e_idem_pears-${count}`, text: 'With a file', held: true },
    ]
    await show('idle')
    const [first, second] = [
      ...(strip()?.querySelectorAll<HTMLButtonElement>('[aria-label="Edit"]') ??
        []),
    ]
    expect([first.disabled, second.disabled]).toEqual([false, true])
    await click(first)
    expect(removeQueued).not.toHaveBeenCalled()
    await write('And the red plums')
    await enter()
    expect(editQueued).toHaveBeenCalledExactlyOnceWith(
      's-1',
      plums().id,
      'And the red plums',
    )
    expect(queueMessage).not.toHaveBeenCalled()
    expect(rows()).toEqual(['And the red plums', 'With a file'])
  })

  it('goes to the composer when the message is gone', async () => {
    await edit()
    editQueued.mockResolvedValue(false)
    await write('And the red plums')
    await enter()
    expect(mocks.draft).toBe('And the red plums')
    expect(queueMessage).not.toHaveBeenCalled()
  })

  it('says so when nobody can tell whether it was saved', async () => {
    await edit()
    editQueued.mockRejectedValue(new Error('connection lost'))
    await write('And the red plums')
    await enter()
    expect(mocks.draft).toBe('And the red plums')
    expect(words('system')).toEqual([
      expect.stringContaining('may have been saved'),
    ])
    expect(queueMessage).not.toHaveBeenCalled()
  })

  it('has no Resume beside it, which would send the original', async () => {
    await edit()
    expect(resume()?.disabled).toBe(true)
  })

  it('survives a Resume somewhere else', async () => {
    const row = await edit()
    await write('And the red plums')
    queue = []
    await show('working', {
      messages: [{ ...row, role: 'user', content: row.text, createdAt: 1 }],
    })
    await act(async () => ring())
    await pass()
    expect(mocks.draft).toBe('And the red plums')
    expect(queueMessage).not.toHaveBeenCalled()
  })
})

// Prevents: a message going out behind the ones it stood before, because its edit has to be
// sent anew: files, mentions and skills are read while a message is sent.
it('an edit that is sent anew goes back to its place', async () => {
  const moveQueued = vi.fn(async () => true)
  can = { moveQueued }
  const first = await queueDraft('Plums')
  const second = await queueDraft('Pears')
  const third = await queueDraft('Figs')
  queue = [first, second, third]
  await act(async () => ring())
  await pass()
  removeQueued.mockImplementationOnce(async () => {
    queue = [second, third]
    return true
  })
  // Gone meanwhile: the next one marks the place.
  moveQueued.mockResolvedValueOnce(false)
  await click(strip()?.querySelector<HTMLElement>('[aria-label="Edit"]'))
  await write('Plums from #file(garden.md)')
  await enter()
  expect(removeQueued).toHaveBeenCalledExactlyOnceWith('s-1', first.id)
  const { messageId } = queueMessage.mock.calls.at(-1)?.[2] ?? {}
  const anew = `e_idem_${messageId}`
  expect(moveQueued.mock.calls).toEqual([
    ['s-1', anew, second.id],
    ['s-1', anew, third.id],
  ])
  expect(rows()[0]).toContain('Pears')
  expect(rows()[1]).toContain('Plums from')
  expect(rows()[2]).toContain('Figs')
})

// Prevents: this tab showing the order it once arranged while the messages go in another.
it('the order of the queue is the one it has, also after it was arranged here', async () => {
  can = { moveQueued: vi.fn(async () => true) }
  const first = await queueDraft('Plums')
  const second = await queueDraft('Pears')
  queue = [first, second]
  await act(async () => ring())
  await pass()
  await click(strip()?.querySelector<HTMLElement>('[aria-label="Move down"]'))
  expect(rows()).toEqual(['Pears', 'Plums'])
  queue = [second, first]
  await act(async () => ring())
  await pass()
  expect(rows()).toEqual(['Pears', 'Plums'])
  // Another tab puts them back.
  queue = [first, second]
  await act(async () => ring())
  await pass()
  expect(rows()).toEqual(['Plums', 'Pears'])
})

describe('a paused `/clear`', () => {
  const clear = (more: Partial<Row> = {}): Row => ({
    id: `e_idem_m-${count}_clear`,
    text: '/clear',
    plain: true,
    canHold: true,
    ...more,
  })
  const pears = (more: Partial<Row> = {}): Row => ({
    id: `e_idem_pears-${count}`,
    text: 'The pears',
    plain: true,
    canHold: true,
    ...more,
  })

  // Prevents: a message for the old session read by the fresh one, because the
  // person edited it or only looked at it.
  it('keeps a message before it that is edited or looked at', async () => {
    const own = await queueDraft('And the plums')
    queue = [own, clear(), pears()].map((row) => ({ ...row, held: true }))
    await show('idle')
    queueMessage.mockClear()
    const editor = () =>
      host.querySelector('[contenteditable="true"]')?.textContent
    // Past the `/clear`, which has no words to change.
    await press('ArrowUp', 38)
    expect(editor()).toBe('The pears')
    await press('ArrowUp', 38)
    expect(editor()).toBe('And the plums')
    await press('ArrowDown', 40)
    await press('ArrowDown', 40)
    expect(editor()).toBe('')
    expect(rows()).toEqual(['And the plums', '/clear', 'The pears'])

    await click(strip()?.querySelector<HTMLElement>('[aria-label="Edit"]'))
    await write('And the red plums')
    await enter()
    expect(editQueued).toHaveBeenCalledExactlyOnceWith(
      's-1',
      own.id,
      'And the red plums',
    )
    expect(removeQueued).not.toHaveBeenCalled()
    expect(queueMessage).not.toHaveBeenCalled()
    expect(rows()).toEqual(['And the red plums', '/clear', 'The pears'])
  })

  // Prevents: a `/clear` lost by a Stop, or asked for a second time, with the
  // messages behind it sent into the old session on Resume.
  it('stays where it is after a Stop, and goes on with Resume', async () => {
    setChatCapabilitiesForTests({ stopAndHold: true })
    const own = await queueDraft('And the plums')
    queue = [own, clear(), pears()]
    await act(async () => ring())
    await pass()
    stopAndHold.mockImplementation(async () => {
      queue = (queue ?? []).map((row) => ({ ...row, held: true }))
      return true
    })
    mocks.draft = ''
    await click(
      host.querySelector<HTMLElement>('[aria-label="stop generating"]'),
    )
    await show('idle')
    expect(removeQueued).not.toHaveBeenCalled()
    expect(rows()).toEqual(['And the plums', '/clear', 'The pears'])
    expect(mocks.draft).toBe('')
    expect(host.querySelector('[data-fresh-session]')).toBeNull()
    queue = []
    await click(resume())
    expect(resumeQueued).toHaveBeenCalledExactlyOnceWith('s-1')
    expect(strip()).toBeNull()
  })
})

describe('Stop with a harness that holds the queue', () => {
  beforeEach(() => setChatCapabilitiesForTests({ stopAndHold: true }))
  const pressStop = () =>
    click(host.querySelector<HTMLElement>('[aria-label="stop generating"]'))
  const holdAll = () => {
    queue = (queue ?? []).map((row) => ({ ...row, held: true }))
  }

  it('leaves everything in place, paused, and takes nothing out', async () => {
    const own = await queueDraft('And the plums')
    queue = [
      own,
      { id: `e_idem_pears-${count}`, text: 'The pears', canHold: true },
    ]
    await act(async () => ring())
    await pass()
    stopAndHold.mockImplementation(async () => {
      holdAll()
      return true
    })
    mocks.draft = ''
    await pressStop()
    expect(stopAndHold).toHaveBeenCalledExactlyOnceWith('s-1', [])
    expect(abortRun).not.toHaveBeenCalled()
    expect(removeQueued).not.toHaveBeenCalled()
    await show('idle')
    expect(rows()).toEqual(['And the plums', 'The pears'])
    expect(resume()).toBeDefined()
    expect(words('user')).toEqual([])
    expect(mocks.draft).toBe('')
  })

  it('takes back first what a client queued that shows no held messages', async () => {
    const own = await queueDraft('And the plums')
    const id = `e_idem_pears-${count}`
    queue = [own, { id, text: 'The pears' }]
    await act(async () => ring())
    await pass()
    mocks.draft = ''
    let answer = (_removed: boolean) => {}
    removeQueued.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    stopAndHold.mockImplementation(async () => {
      holdAll()
      return true
    })
    await pressStop()
    // Not stopped before it is out: the turn's end would send it.
    expect(removeQueued).toHaveBeenCalledExactlyOnceWith('s-1', id)
    expect(stopAndHold).not.toHaveBeenCalled()
    queue = [own]
    await act(async () => answer(true))
    await pass()
    expect(stopAndHold).toHaveBeenCalledExactlyOnceWith('s-1', [])
    expect(mocks.draft).toBe('The pears')
    await show('idle')
    expect(rows()).toEqual(['And the plums'])
    expect(resume()).toBeDefined()
    expect(words('user')).toEqual([])
  })

  it('says so when the turn is stopped but the queue is not paused', async () => {
    await queueDraft('And the plums')
    stopAndHold.mockResolvedValue(false)
    await pressStop()
    expect(words('system')).toEqual([
      expect.stringContaining('could not pause your queued messages'),
    ])
  })

  it('shows nothing as sent while the call is out', async () => {
    const own = await queueDraft('And the plums')
    queue = [
      own,
      { id: `e_idem_pears-${count}`, text: 'The pears', canHold: true },
    ]
    await act(async () => ring())
    await pass()
    let answer = noop
    stopAndHold.mockReturnValue(
      new Promise<void>((resolve) => {
        answer = resolve
      }),
    )
    await pressStop()
    await pass(5_000)
    expect(rows()).toEqual(['And the plums', 'The pears'])
    expect(words('user')).toEqual([])
    holdAll()
    await act(async () => answer())
    await pass()
    expect(rows()).toEqual(['And the plums', 'The pears'])
    expect(resume()).toBeDefined()
    expect(words('user')).toEqual([])
  })

  it('names a message still on its way, which is then paused too', async () => {
    let sent = noop
    queueMessage.mockReturnValue(
      new Promise<void>((resolve) => {
        sent = resolve
      }),
    )
    const own = await queueDraft('And the plums')
    await pressStop()
    expect(stopAndHold).toHaveBeenCalledExactlyOnceWith('s-1', [own.id])
    await show('idle')
    expect(rows()).toEqual(['And the plums'])
    // It arrives, and the harness holds it.
    queue = [{ ...own, held: true }]
    await act(async () => sent())
    await pass()
    expect(rows()).toEqual(['And the plums'])
    expect(resume()).toBeDefined()
    expect(words('user')).toEqual([])
  })

  it('names what another view of the chat is still sending', async () => {
    let sent = noop
    queueMessage.mockReturnValue(
      new Promise<void>((resolve) => {
        sent = resolve
      }),
    )
    const own = await queueDraft('And the plums')
    const [firstHost, firstRoot] = [host, root]
    host = document.body.appendChild(document.createElement('div'))
    root = createRoot(host)
    await show('working')
    expect(rows()).toEqual([])
    await pressStop()
    expect(stopAndHold).toHaveBeenCalledExactlyOnceWith('s-1', [own.id])
    // Answered: the next Stop has nothing to name.
    await act(async () => sent())
    await act(async () => firstRoot.unmount())
    firstHost.remove()
    await show('idle')
    await show('working')
    await pressStop()
    expect(stopAndHold).toHaveBeenLastCalledWith('s-1', [])
  })

  it('that did not go out leaves the turn running and the queue as it was', async () => {
    const own = await queueDraft('And the plums')
    queue = [own]
    stopAndHold.mockRejectedValue(new Error('connection lost'))
    await pressStop()
    expect(rows()).toEqual(['And the plums'])
    expect(resume()).toBeUndefined()
    expect(words('user')).toEqual([])
    expect(host.querySelector('[aria-label="stop generating"]')).not.toBeNull()
  })
})

describe('with a harness that goes on with a stopped chat', () => {
  beforeEach(() => setChatCapabilitiesForTests({ resume: true }))
  const sendButton = (label: string) =>
    host.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)

  it('the send button resumes, and what waited goes with it', async () => {
    queue = [plums({ held: true })]
    await show('idle')
    expect(rows()).toEqual(['And the plums'])
    resumeTurn.mockImplementation(async () => {
      queue = []
      resumeState.mockResolvedValue({
        how: null,
        turnId: 't-2',
        untilMs: null,
        passing: false,
      })
    })

    await click(sendButton('resume'))

    expect(resumeTurn).toHaveBeenCalledExactlyOnceWith('s-1', {
      turnId: 't-1',
      model: 'openai::gpt-6-astra',
      thinkingLevel: 'default',
    })
    // The harness released them: nothing here does it a second time.
    expect(resumeQueued).not.toHaveBeenCalled()
    expect(strip()).toBeNull()
    expect(sendButton('send message')).not.toBeNull()
    expect(said).toEqual([])
  })

  it('there is one Resume at a time, and always one', async () => {
    queue = [plums({ held: true })]
    await show('idle')
    expect(sendButton('resume')).not.toBeNull()
    expect(resume()).toBeUndefined()
    // The message box has Stop then.
    await show('working')
    expect(sendButton('resume')).toBeNull()
    expect(resume()).toBeDefined()
    // A card waits, say: the queue can still be sent.
    const cannot = { how: null, turnId: 't-1', untilMs: null, passing: true }
    resumeState.mockResolvedValue(cannot)
    await show('idle')
    expect(sendButton('resume')).toBeNull()
    expect(resume()).toBeDefined()
    await show('working')
    resumeState.mockRejectedValue(new Error('connection lost'))
    await show('idle')
    expect(sendButton('resume')).toBeNull()
    expect(resume()).toBeDefined()
  })

  it('writing turns it back into Send', async () => {
    await show('idle')
    expect(sendButton('resume')).not.toBeNull()
    await write('Do this instead')
    expect(sendButton('resume')).toBeNull()
    expect(sendButton('send message')).not.toBeNull()
  })

  it('a chat that works or only reads has none', async () => {
    await show('working')
    expect(sendButton('resume')).toBeNull()
    await show('idle', { sessionMetadata: { read_only: true } })
    expect(sendButton('resume')).toBeNull()
    expect(resumeState).not.toHaveBeenCalled()
  })
})

describe('a message that waits for the end of the turn', () => {
  const sendNow = () =>
    [...(strip()?.querySelectorAll('button') ?? [])].filter((button) =>
      button.textContent?.startsWith('Send now'),
    )
  const afterTurn = () => queueMessage.mock.calls.at(-1)?.[2]?.afterTurn
  beforeEach(() => {
    localStorage.clear()
    setChatCapabilitiesForTests({ sendQueued: true })
  })

  it('joins the turn by default, and waits when the setting says Queue', async () => {
    await show('working')
    await write('And the plums')
    await click(host.querySelector<HTMLElement>('[aria-label="steer message"]'))
    expect(afterTurn()).toBeUndefined()

    await act(async () => saveFollowUp('queue'))
    await write('And the pears')
    await click(host.querySelector<HTMLElement>('[aria-label="queue message"]'))
    expect(afterTurn()).toBe(true)
  })

  it('is what a /compact is while the agent works', async () => {
    await show('working')
    await write('/compact keep the plums')
    await click(host.querySelector<HTMLElement>('[aria-label="steer message"]'))
    expect(sendCompactCommand).toHaveBeenCalledExactlyOnceWith(
      's-1',
      expect.anything(),
      '/compact keep the plums',
      expect.any(String),
    )
    expect(queueMessage).not.toHaveBeenCalled()
    expect(strip()?.textContent).toContain('/compact keep the plums')
    expect(said).toEqual([])
  })

  it('is not asked to wait by a harness that knows nothing of it', async () => {
    setChatCapabilitiesForTests(null)
    saveFollowUp('queue')
    await show('working')
    await write('And the plums')
    await click(host.querySelector<HTMLElement>('[aria-label="queue message"]'))
    expect(afterTurn()).toBeUndefined()
  })

  it('goes at once with Send now, alone', async () => {
    queue = [plums({ afterTurn: true }), { id: 'e_2', text: 'joins by itself' }]
    await show('working')
    expect(sendNow()).toHaveLength(1)
    await click(sendNow()[0])
    expect(sendQueued).toHaveBeenCalledExactlyOnceWith('s-1', plums().id)
    expect(removeQueued).not.toHaveBeenCalled()
    expect(said).toEqual([])
  })

  it('says so when nobody knows whether it went', async () => {
    queue = [plums({ held: true })]
    sendQueued.mockRejectedValue(new Error('timed out'))
    await show('idle')
    await click(sendNow()[0])
    expect(words('system')).toEqual([expect.stringContaining('could not tell')])
    expect(rows()[0]).toContain('And the plums')
  })

  it('is not shown as sent while a question keeps it waiting', async () => {
    const row = await queueDraft('And the plums')
    queue = [{ ...row, afterTurn: true }]
    await show('idle')
    await pass(60_000)
    expect(rows()[0]).toContain('And the plums')
    expect(words('user')).toEqual([])
    expect(sendNow()).toHaveLength(1)
  })

  it('is edited in its place while a question keeps it waiting', async () => {
    const row = plums({ afterTurn: true, plain: true })
    queue = [row]
    await show('idle')
    await click(strip()?.querySelector<HTMLElement>('li [aria-label="Edit"]'))
    await write('And the pears')
    await enter()
    expect(editQueued).toHaveBeenCalledWith('s-1', row.id, 'And the pears')
    // Sent as a new message it would answer the question.
    expect(removeQueued).not.toHaveBeenCalled()
    expect(queueMessage).not.toHaveBeenCalled()
    expect(words('user')).toEqual([])
  })
})

it('unlocks the model under a running turn only for a message that follows it', async () => {
  const picker = () =>
    host.querySelector<HTMLButtonElement>('button[data-model-trigger]')
  setChatCapabilitiesForTests({ repickQueued: true })
  can = { repickQueued: async () => 1 }
  queue = [plums({ afterTurn: true })]
  await show('working')
  expect(picker()?.disabled).toBe(true)
  queue = [plums({ afterTurn: true, follows: true })]
  await act(async () => ring())
  await pass()
  expect(picker()?.disabled).toBe(false)
})

describe("the queue's keys", () => {
  const press = async (key: string, init: KeyboardEventInit, on?: Element) => {
    const target = on ?? host.querySelector('[contenteditable="true"]')
    const event = new KeyboardEvent('keydown', {
      key,
      bubbles: true,
      cancelable: true,
      ...init,
    })
    await act(async () => target?.dispatchEvent(event))
    await pass()
    return event.defaultPrevented
  }
  const sendFirst = { ctrlKey: true, shiftKey: true }
  /** The caret in the first line of the draft. */
  const caret = (offset: number) => {
    const box = host.querySelector('[contenteditable="true"]')
    const walker = box && document.createTreeWalker(box, NodeFilter.SHOW_TEXT)
    const text = walker?.nextNode()
    if (!text) throw new Error('nothing is written')
    document.getSelection()?.collapse(text, offset)
  }
  beforeEach(() => {
    localStorage.clear()
    setChatCapabilitiesForTests({ sendQueued: true })
  })

  it('sends the first one, and only once while the keys are held', async () => {
    queue = [
      plums({ held: true, plain: true }),
      { id: `e_idem_pears-${count}`, text: 'Pears', held: true, plain: true },
    ]
    await show('idle')
    await write('my draft')
    expect(await press('Enter', { ...sendFirst, repeat: true })).toBe(true)
    expect(sendQueued).not.toHaveBeenCalled()
    await press('Enter', sendFirst)
    expect(sendQueued).toHaveBeenCalledExactlyOnceWith('s-1', queue[0].id)
    expect(queueMessage).not.toHaveBeenCalled()
  })

  it('does not send one again that the agent may have', async () => {
    queue = [
      plums({ held: true, unconfirmed: true, plain: true }),
      { id: `e_idem_pears-${count}`, text: 'Pears', held: true, plain: true },
    ]
    await show('idle')
    expect(await press('Enter', sendFirst)).toBe(true)
    expect(sendQueued).not.toHaveBeenCalled()
    expect(strip()?.querySelector('kbd')).toBeNull()
  })

  it('opens the latest one beside a draft', async () => {
    queue = [
      plums({ held: true, plain: true }),
      { id: `e_idem_pears-${count}`, text: 'Pears', held: true, plain: true },
    ]
    await show('idle')
    await write('my draft')
    // From the middle of the words it is the caret's.
    caret(3)
    expect(await press('ArrowUp', { altKey: true })).toBe(false)
    caret(0)
    expect(await press('ArrowUp', { altKey: true })).toBe(true)
    expect(
      host.querySelector('[contenteditable="true"]')?.textContent,
    ).toContain('Pears')
    expect(strip()?.querySelectorAll('li')[1].textContent).toContain(
      'Editing in the message box',
    )
  })

  it('is not for what is typed elsewhere: a card in the chat, or a dialog', async () => {
    queue = [plums({ held: true, plain: true })]
    await show('idle')
    const field = document.createElement('textarea')
    strip()?.append(field)
    await press('Enter', sendFirst, field)
    expect(sendQueued).not.toHaveBeenCalled()
  })

  it('goes before the opposite send only while nothing is written', async () => {
    localStorage.setItem('iii-send-key', 'mod-enter')
    queue = [plums({ afterTurn: true, plain: true })]
    await show('working')
    await write('And the pears')
    mocks.draft = 'And the pears'
    await press('Enter', sendFirst)
    expect(sendQueued).not.toHaveBeenCalled()
  })

  it('sends the first one with Ctrl+Enter from an empty message box', async () => {
    queue = [plums({ held: true, plain: true })]
    await show('idle')
    expect(await press('Enter', { ctrlKey: true })).toBe(true)
    expect(sendQueued).toHaveBeenCalledExactlyOnceWith('s-1', queue[0].id)
  })

  it('leaves Ctrl+Enter to what is written', async () => {
    queue = [plums({ held: true, plain: true })]
    await show('idle')
    await write('And the pears')
    mocks.draft = 'And the pears'
    await press('Enter', { ctrlKey: true })
    expect(sendQueued).not.toHaveBeenCalled()
  })

  it('on a Mac Ctrl+Enter is never what is written', async () => {
    const agent = vi.spyOn(navigator, 'userAgent', 'get')
    agent.mockReturnValue('Macintosh; Mac OS X')
    queue = [plums({ held: true, plain: true })]
    await show('idle')
    await write('And the pears')
    mocks.draft = 'And the pears'
    await press('Enter', { ctrlKey: true })
    agent.mockRestore()
    expect(sendQueued).toHaveBeenCalledExactlyOnceWith('s-1', queue[0].id)
  })

  it('leaves the keys alone when nothing waits', async () => {
    await show('idle')
    expect(await press('ArrowUp', { altKey: true })).toBe(false)
    await press('Enter', sendFirst)
    expect(sendQueued).not.toHaveBeenCalled()
  })
})
