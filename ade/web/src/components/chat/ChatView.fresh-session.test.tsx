// @vitest-environment jsdom
import { act, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { attachToComposer, insertIntoComposer } from '@/lib/composer-insert'
import {
  armFreshSession,
  freshSessionState,
  resetFreshSessionsForTests,
} from '@/lib/fresh-session'
import { NOBODY_CHECKS } from '@/lib/goal'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import { type KeptMessage, setOutboxStoreForTests } from '@/lib/outbox'
import type { Conversation, Message } from '@/types/chat'

/**
 * After `/clear` the next message starts a fresh session, and only that one:
 * typed into the composer the chat really mounts, down to what is sent. The
 * harness gets a plain `/clear` right before it.
 */

const engine = vi.hoisted(() => vi.fn(async (): Promise<unknown> => null))
const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: engine }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
const expand = vi.hoisted(() => vi.fn())
vi.mock('@/lib/slash-commands', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  expandSlashInvocations: expand,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./AgentProfilePicker', () => ({
  AgentProfilePicker: ({
    onPickInNewChat,
  }: {
    onPickInNewChat?: (profile: { id: string }) => void
  }) => (
    <button
      type="button"
      aria-label="pick another agent"
      onClick={() => onPickInNewChat?.({ id: 'reviewer' })}
    />
  ),
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  // The queue stands at its end.
  MessageList: ({ queue }: { queue?: ReactNode }) => queue ?? null,
}))

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const chat: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: MODEL,
  started: true,
  hydrated: true,
  status: 'idle',
  messages: [{ id: 'e1', role: 'assistant', content: 'Done.', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

function canClear(clear: boolean, stopAndHold = false) {
  setChatCapabilitiesForTests({
    harnesses: true,
    sideChats: true,
    stopAndHold,
    checkGoals: true,
  })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      {
        ...BUILT_IN_HARNESS,
        capabilities: { ...ALL_HARNESS_CAPABILITIES, clear, goal: true },
      },
    ],
  })
}

let root: Root
let host: HTMLDivElement
let draft: string | undefined
let said: Message[]
let saved: (string | undefined)[]
/** The messages this browser keeps for a reload. */
let kept: Map<string, KeptMessage>

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // The menu measures the caret and its frame; jsdom does neither.
  Object.defineProperty(Range.prototype, 'getBoundingClientRect', {
    configurable: true,
    value: () => new DOMRect(),
  })
  Element.prototype.scrollIntoView = () => {}
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  draft = undefined
  expand.mockReset()
  expand.mockResolvedValue([])
  canClear(true)
  said = []
  saved = []
  kept = new Map()
  setOutboxStoreForTests({
    all: async () => [...kept.values()],
    put: async (message) => void kept.set(message.id, message),
    patch: async (id, change) => {
      const message = kept.get(id)
      if (message) kept.set(id, { ...message, ...change })
    },
    remove: async (id) => void kept.delete(id),
    claim: async () => true,
  })
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => draft,
    setDraftText: (_id: string, text: string) => {
      draft = text
    },
    getDraftAttachments: () => undefined,
    setDraftAttachments: () => {},
    saveDraftNow: async (_id: string, next?: { text: string }) => {
      saved.push(next?.text ?? draft)
      return true
    },
    settleUnsentMessage: () => {},
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: false,
  }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  resetFreshSessionsForTests()
  setOutboxStoreForTests(null)
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20))
  })

async function open(
  backend: Partial<ChatBackend>,
  over = {},
  side?: ComponentProps<typeof ChatView>['side'],
  onStartNewChat?: ComponentProps<typeof ChatView>['onStartNewChat'],
) {
  const noop = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{ ...chat, ...over }}
          backend={{ id: 'real', ...backend } as unknown as ChatBackend}
          modelOptions={[{ id: MODEL, label: 'Astra' }]}
          catalogLoading={false}
          side={side}
          onStartNewChat={onStartNewChat}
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
  await settle()
}

async function press(label: string) {
  await act(async () =>
    host.querySelector<HTMLElement>(`[aria-label="${label}"]`)?.click(),
  )
  await settle()
}
const lastNotice = () =>
  said.flatMap((m) => (m.role === 'system' ? [m.content] : [])).at(-1)
const banner = () => host.querySelector('[data-fresh-session]')

/** Types `text` and presses the button. */
async function say(text: string) {
  await act(async () => insertIntoComposer(text))
  await settle()
  await press(
    host.querySelector('[aria-label="queue message"]')
      ? 'queue message'
      : 'send message',
  )
}
const editor = () => host.querySelector('[contenteditable="true"]')?.textContent
const working = { status: 'working' as const }

/** What reached the harness, in order. */
let sent: string[]
beforeEach(() => {
  sent = []
})
type Clear = NonNullable<ChatBackend['clearSession']>
type Queue = NonNullable<ChatBackend['queueMessage']>
/** A backend that notes what it is sent. While the chat works, `/clear` waits. */
function harness(over: Partial<ChatBackend> = {}) {
  const clearSession = vi.fn<Clear>(async () => {
    sent.push('/clear')
    return !over.stream
  })
  return {
    clearSession,
    queueMessage: vi.fn(async (text: string) => {
      sent.push(text)
    }),
    removeQueued: vi.fn(async () => true),
    abortRun: vi.fn(async () => {}),
    ...over,
  }
}
const quiet = (over: Partial<ChatBackend> = {}) =>
  harness({
    stream: vi.fn<ChatBackend['stream']>((text) => {
      sent.push(text)
      return (async function* () {})()
    }),
    ...over,
  })
/** An answer that comes when the test says so. */
function later<T>() {
  let answer: (value: T) => void = () => {}
  let refuse: (error: Error) => void = () => {}
  const promise = new Promise<T>((resolve, reject) => {
    answer = resolve
    refuse = reject
  })
  const now = async (come: () => void) => {
    await act(async () => come())
    await settle()
  }
  return {
    promise,
    answer: (value: T) => now(() => answer(value)),
    refuse: (text: string) => now(() => refuse(new Error(text))),
  }
}
const queuedRows = () => [
  ...host.querySelectorAll('[aria-label="queued messages"] .chat-queued'),
]
const wordsOf = (row: Element) =>
  row.querySelector('[data-queued-bubble]')?.textContent
const strip = () => queuedRows().map(wordsOf)

// Prevents: a `/clear` that is sent too early, or once more for each message.
it('says so above the composer, and goes out right before the next message', async () => {
  const backend = harness()
  await open(backend, working)
  expect(banner()).toBeNull()
  await say('/clear')
  expect(sent).toEqual([])
  expect(banner()?.textContent).toContain('starts a fresh session')
  await say('What now?')
  expect(banner()).toBeNull()
  await say('And then?')
  expect(sent).toEqual(['/clear', 'What now?', 'And then?'])
})

// Prevents: a quiet chat, which sends another way, going on in the old session.
it('does so in a quiet chat too', async () => {
  const backend = quiet()
  await open(backend)
  await say('/clear')
  await say('What now?')
  expect(sent).toEqual(['/clear', 'What now?'])
  const [, , options] = vi.mocked(backend.stream as ChatBackend['stream']).mock
    .calls[0]
  expect(backend.clearSession).toHaveBeenCalledWith(
    's-1',
    `${options?.messageId}_clear`,
  )
})

// Prevents: a banner that can't be taken back.
it('one press keeps the session', async () => {
  await open(quiet())
  await say('/clear')
  const focus = vi.spyOn(HTMLElement.prototype, 'focus')
  await press('Keep the current session')
  // The button is gone, and the focus with it.
  expect(focus.mock.contexts).toContain(
    host.querySelector('[contenteditable="true"]'),
  )
  focus.mockRestore()
  expect(document.body.textContent).toContain(
    'Your next message goes on in the current session.',
  )
  expect(banner()).toBeNull()
  expect(freshSessionState('s-1')).toBeNull()
  await say('What now?')
  expect(sent).toEqual(['What now?'])
})

// Prevents: words that go to the old session, or are lost, because the harness
// would not start a fresh one.
it('sends nothing when it is refused, and says why', async () => {
  const backend = quiet()
  vi.mocked(backend.clearSession).mockRejectedValueOnce(
    new Error('This chat waits for your answer.'),
  )
  await open(backend)
  await say('/clear')
  await say('What now?')
  expect(sent).toEqual([])
  expect(said.some((m) => m.role === 'user')).toBe(false)
  expect(editor()).toContain('What now?')
  expect(lastNotice()).toContain('This chat waits for your answer.')
  expect(banner()).not.toBeNull()
  await press('send message')
  expect(sent).toEqual(['/clear', 'What now?'])
  expect(banner()).toBeNull()
})

// Prevents: a second `/clear` for a message that only failed after the first.
it('is over once it was accepted, also when the message then fails', async () => {
  const backend = harness()
  vi.mocked(backend.queueMessage).mockRejectedValueOnce(new Error('down'))
  await open(backend, working)
  await say('/clear')
  await say('What now?')
  expect(editor()).toContain('What now?')
  expect(banner()).toBeNull()
  await press('queue message')
  expect(sent).toEqual(['/clear', 'What now?'])
})

// Prevents: a chat with nothing said yet asked to put it away.
it('is not sent where nothing was said', async () => {
  armFreshSession('s-1')
  await open(quiet(), { messages: [] })
  await say('Hello')
  expect(sent).toEqual(['Hello'])
  expect(banner()).toBeNull()
})

/** A harness that works and keeps a queue, as the real one does. */
function withQueue() {
  const queue: { id: string; text: string; queuedAt: number }[] = []
  let ring = () => {}
  const put = (id: string, text: string) => {
    queue.push({ id, text, queuedAt: queue.length })
    ring()
  }
  const take = (id: string) => {
    const at = queue.findIndex((row) => row.id === id)
    return at < 0 ? undefined : queue.splice(at, 1)[0]
  }
  const moveQueued = vi.fn(
    async (_session: string, id: string, before: string | null) => {
      if (!queue.some((row) => row.id === before)) return false
      const row = take(id)
      if (!row) return false
      queue.splice(
        queue.findIndex((other) => other.id === before),
        0,
        row,
      )
      ring()
      return true
    },
  )
  const backend = harness({
    queueMessage: async (text, _model, options) =>
      put(`e_idem_${options?.messageId}`, text),
    clearSession: async (_session, key) => {
      put(`e_idem_${key}`, '/clear')
      return true
    },
    listQueued: async () => [...queue],
    removeQueued: async (_session, id) => Boolean(take(id)),
    moveQueued,
    onQueuedMessage: (_id, listener) => {
      ring = listener
      return () => {}
    },
  })
  return {
    backend,
    moveQueued,
    texts: () => queue.map((row) => row.text),
    /** `/clear` leaves the queue: its turn came, or the person removed it. */
    dropClear: () => take(queue.find((row) => row.text === '/clear')?.id ?? ''),
  }
}

describe('in the queue', () => {
  // Prevents: a row out of its place, which tells the wrong messages apart, or
  // one that opens in the composer and is sent back as words.
  it('is a row of its own, to remove but not to edit', async () => {
    const backend = harness()
    await open(backend, working)
    await say('Before.')
    await say('/clear')
    await say('After.')
    expect(strip()).toHaveLength(3)
    const clear = queuedRows().find((row) => wordsOf(row) === '/clear')
    const button = (label: string) =>
      clear?.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)
    expect(button('Edit')?.disabled).toBe(true)
    await act(async () => button('Remove from queue')?.click())
    await settle()
    const [, key] = vi.mocked(backend.clearSession).mock.calls[0]
    expect(backend.removeQueued).toHaveBeenCalledExactlyOnceWith(
      's-1',
      `e_idem_${key}`,
    )
    expect(strip()).toEqual(['Before.', 'After.'])
    expect(banner()).toBeNull()
  })

  // Prevents: a strip that shows `/clear` behind the message it stands before.
  it('stands where the harness has it', async () => {
    await open(withQueue().backend, working)
    await say('Before.')
    await say('/clear')
    await say('After.')
    expect(strip()).toEqual(['Before.', '/clear', 'After.'])
  })

  // Prevents: "/clear" written in front of the person's words by a Stop, or the
  // words sent into the old session afterwards.
  it('is taken back by Stop, and waits for the next message again', async () => {
    const backend = harness()
    await open(backend, working)
    await say('/clear')
    await say('What now?')
    await press('stop generating')
    expect(backend.removeQueued).toHaveBeenCalledTimes(2)
    expect(editor()).toBe('What now?')
    expect(saved.join()).not.toContain('/clear')
    expect(lastNotice()).toContain('Your queued message was not sent')
    expect(banner()).not.toBeNull()
  })

  // Prevents: the banner back over a session that is fresh by then.
  it('stays done when Stop comes too late for it', async () => {
    const backend = harness({
      removeQueued: vi.fn(async (_session, id) => !id.endsWith('_clear')),
    })
    await open(backend, working)
    await say('/clear')
    await say('What now?')
    await press('stop generating')
    expect(editor()).toBe('What now?')
    expect(banner()).toBeNull()
  })
})

describe('between `/clear` and its message', () => {
  // Prevents: a message sent after the person pressed Stop, and a `/clear` left
  // in the queue that nobody sees.
  it('a Stop holds both back', async () => {
    const clear = later<boolean>()
    const clearSession = vi.fn<Clear>(() => clear.promise)
    const backend = harness({ clearSession })
    await open(backend, working)
    await say('/clear')
    await say('What now?')
    await press('stop generating')
    await clear.answer(true)
    expect(backend.removeQueued).toHaveBeenCalledExactlyOnceWith(
      's-1',
      `e_idem_${clearSession.mock.calls[0][1]}`,
    )
    expect(sent).toEqual([])
    expect(editor()).toBe('What now?')
    expect(banner()).not.toBeNull()
  })

  // Prevents: a `/clear` that arrives after a Stop and runs by itself, or one
  // that is held and asked for once more.
  it('a Stop that holds the queue names it, and leaves it there', async () => {
    canClear(true, true)
    const clear = later<boolean>()
    const clearSession = vi.fn<Clear>(() => clear.promise)
    const stopAndHold = vi.fn(async () => true)
    const backend = harness({ clearSession, stopAndHold })
    await open(backend, working)
    await say('/clear')
    await say('What now?')
    await press('stop generating')
    expect(stopAndHold).toHaveBeenCalledExactlyOnceWith('s-1', [
      `e_idem_${clearSession.mock.calls[0][1]}`,
    ])
    await clear.answer(true)
    expect(backend.removeQueued).not.toHaveBeenCalled()
    expect(sent).toEqual([])
    expect(editor()).toBe('What now?')
    expect(strip()).toEqual(['/clear'])
    expect(banner()).toBeNull()
  })

  // Prevents: a chat that looks dead while an agent lets go of its session, or
  // an X that can't take back what is sent.
  it('says that it starts one', async () => {
    const clear = later<boolean>()
    await open(quiet({ clearSession: () => clear.promise }))
    await say('/clear')
    await say('What now?')
    expect(banner()?.textContent).toContain('Starting a fresh session…')
    expect(banner()?.querySelector('button')).toBeNull()
    await clear.answer(false)
    expect(banner()).toBeNull()
  })

  // Prevents: words that come back twice, or go out, when Stop comes while the
  // message still gets ready.
  it('a Stop holds back a message whose `/clear` waits already', async () => {
    const skills = later<never[]>()
    expand.mockReturnValue(skills.promise)
    await open(harness(), working)
    await say('/clear')
    await say('What now?')
    expect(sent).toEqual(['/clear'])
    await press('stop generating')
    await skills.answer([])
    expect(sent).toEqual(['/clear'])
    expect(editor()).toBe('What now?')
    expect(banner()).not.toBeNull()
  })

  // Prevents: a second message overtaking `/clear` into the old session, or a
  // second `/clear` that parts the two.
  it('a second message waits for the same one', async () => {
    const clear = later<boolean>()
    const clearSession = vi.fn(() => {
      sent.push('/clear')
      return clear.promise
    })
    await open(quiet({ clearSession }))
    await say('/clear')
    await say('What now?')
    await say('And then?')
    expect(sent).toEqual(['/clear'])
    await clear.answer(false)
    expect(sent).toEqual(['/clear', 'What now?', 'And then?'])
  })

  // Prevents: a message lost by a reload while the harness still lets go.
  it.each(['accepted', 'refused'])(
    'it is kept to be found: %s',
    async (how) => {
      const clear = later<boolean>()
      const stream = (() =>
        (async function* () {
          yield { kind: 'turn-status', phase: 'accepted' }
        })()) as unknown as ChatBackend['stream']
      await open(quiet({ clearSession: () => clear.promise, stream }))
      await say('/clear')
      await say('What now?')
      expect([...kept.values()].map(({ text }) => text)).toEqual(['What now?'])
      expect(editor()).toBe('')
      if (how === 'accepted') await clear.answer(false)
      else await clear.refuse('busy')
      await settle()
      expect(kept.size).toBe(0)
    },
  )

  // Prevents: a second `/clear` forgotten, and its message in the session of
  // the first.
  it('a second `/clear` starts one of its own, after that message', async () => {
    const clear = later<boolean>()
    const clearSession = vi.fn<Clear>(() => {
      sent.push('/clear')
      return clear.promise
    })
    await open(quiet({ clearSession }))
    await say('/clear')
    await say('What now?')
    // It waits in the composer until the harness has the message before it.
    await say('/clear')
    expect(sent).toEqual(['/clear'])
    await clear.answer(false)
    expect(sent).toEqual(['/clear', 'What now?'])
    expect(banner()).not.toBeNull()
    await say('And then?')
    expect(sent).toEqual(['/clear', 'What now?', '/clear', 'And then?'])
  })

  // Prevents: the second message going to the old session when it is refused.
  it('a second message comes back with the first', async () => {
    const clear = later<boolean>()
    await open(quiet({ clearSession: () => clear.promise }))
    await say('/clear')
    await say('What now?')
    await say('And then?')
    await clear.refuse('busy')
    expect(sent).toEqual([])
    expect(editor()).toContain('What now?')
    expect(editor()).toContain('And then?')
    expect(banner()).not.toBeNull()
  })

  // Prevents: words lost, or sent twice, because the person went to another
  // chat meanwhile.
  it.each(['accepted', 'refused'])('the chat can be left: %s', async (how) => {
    const clear = later<boolean>()
    await open(quiet({ clearSession: () => clear.promise }))
    await say('/clear')
    await say('What now?')
    await act(async () => root.render(null))
    if (how === 'accepted') await clear.answer(false)
    else await clear.refuse('busy')
    expect(sent).toEqual(how === 'accepted' ? ['What now?'] : [])
    expect(draft).toBe(how === 'accepted' ? '' : 'What now?')
    expect(freshSessionState('s-1')).toBe(how === 'refused' ? 'armed' : null)
  })
})

describe('a message in front of `/clear` that is taken out while the chat works', () => {
  const behind = 'behind /clear now, so the fresh session gets it'
  /** [Before., /clear, After.], with "Before." in the composer. */
  async function browse(over: Partial<ChatBackend> = {}) {
    const queue = withQueue()
    await open({ ...queue.backend, ...over }, working)
    await say('Before.')
    await say('/clear')
    await say('After.')
    await key('ArrowUp')
    await key('ArrowUp')
    expect(editor()).toBe('Before.')
    return queue
  }
  const write = async (text: string, file?: string) => {
    await act(async () => insertIntoComposer(text, { inline: true }))
    if (file) await act(async () => attachToComposer([new File(['x'], file)]))
    await settle()
  }

  // Prevents: an edit for the old session read by the fresh one.
  it('goes back in front of it, edited', async () => {
    const queue = await browse()
    await write('Now.')
    await press('queue message')
    expect(queue.texts()).toEqual(['Before. Now.', '/clear', 'After.'])
    expect(strip()).toEqual(['Before. Now.', '/clear', 'After.'])
    expect(lastNotice()).toBeUndefined()
  })

  // Prevents: a message in another session because the person looked at it, and
  // one from behind `/clear` pulled into the old session.
  it('goes back in front of it, only looked at', async () => {
    const queue = await browse()
    await key('ArrowDown')
    await key('ArrowDown')
    expect(queue.texts()).toEqual(['Before.', '/clear', 'After.'])
    expect(queue.moveQueued).toHaveBeenCalledTimes(1)
    expect(lastNotice()).toBeUndefined()
  })

  // Prevents: a file, which no edit in place can take, losing the place.
  it('goes back in front of it, with a file', async () => {
    const queue = await browse()
    await write('Read this.', 'plan.txt')
    await act(async () =>
      vi.waitFor(() => expect(editor()).toContain('plan.txt')),
    )
    await press('queue message')
    await act(async () =>
      vi.waitFor(() => expect(queue.moveQueued).toHaveBeenCalledTimes(1)),
    )
    await settle()
    expect(queue.texts()).toEqual(['Before. Read this.', '/clear', 'After.'])
  })

  // Prevents: words in the fresh session without a word about it, or a warning
  // about one that never began.
  it.each([
    ['ran', true],
    ['was removed', false],
  ])('says where it is when `/clear` %s meanwhile', async (_how, ran) => {
    const queue = await browse({ hasMessage: async () => ran })
    queue.dropClear()
    await write('Now.')
    await press('queue message')
    expect(queue.texts()).toEqual(['After.', 'Before. Now.'])
    if (ran) expect(lastNotice()).toContain(behind)
    else expect(lastNotice()).toBeUndefined()
  })

  // Prevents: the same silence when the turn has ended by then, and the message
  // goes out another way.
  it('says so when the turn ended meanwhile', async () => {
    const stream = vi.fn(async function* () {
      yield { kind: 'turn-status', phase: 'accepted' }
    }) as unknown as ChatBackend['stream']
    const over = { stream, hasMessage: async () => true }
    const queue = await browse(over)
    queue.dropClear()
    await open({ ...queue.backend, ...over })
    await write('Now.')
    await press('send message')
    expect(stream).toHaveBeenCalledTimes(1)
    expect(lastNotice()).toContain(behind)
  })
})

// Prevents: a fresh session used up by the message that was sent before it.
it('a message still on its way does not take it', async () => {
  let upload = () => {}
  mocks.ctx = {
    ...mocks.ctx,
    ensureSession: () =>
      new Promise<void>((resolve) => {
        upload = resolve
      }),
  }
  await open(harness(), working)
  await say('Read this.')
  expect(sent).toEqual([])
  await say('/clear')
  await act(async () => upload())
  await settle()
  expect(sent).toEqual(['Read this.'])
  expect(banner()).not.toBeNull()
})

// Prevents: a message for a fresh session read by the old one, because the chat
// moved to a harness that has none.
it('gives the message back when the chat cannot start one any more', async () => {
  await open(harness(), working)
  await say('/clear')
  await act(async () => canClear(false))
  await say('What now?')
  expect(sent).toEqual([])
  expect(editor()).toContain('What now?')
  expect(lastNotice()).toContain('Nothing was sent')
  expect(banner()).toBeNull()
})

// Prevents: "/clear" sent to an agent as a prompt.
it('is never passed on to a harness that cannot', async () => {
  canClear(false)
  await open(harness(), working)
  await say('/clear')
  expect(sent).toEqual([])
  expect(lastNotice()).toBe('Needs a newer harness worker.')
  expect(editor()).toContain('/clear')
})

async function key(name: 'ArrowUp' | 'ArrowDown') {
  await act(async () =>
    host.querySelector('[contenteditable="true"]')?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: name,
        code: name,
        keyCode: name === 'ArrowUp' ? 38 : 40,
        bubbles: true,
        cancelable: true,
      }),
    ),
  )
  await settle()
}

// Prevents: the fresh session going to a message that was sent before it, only
// because the person looked at it or edited it.
it('stays for the next message while older ones are looked at', async () => {
  await open(harness(), working)
  await say('Before.')
  await say('/clear')
  await key('ArrowUp')
  expect(editor()).toContain('Before.')
  await key('ArrowDown')
  expect(sent).toEqual(['Before.', 'Before.'])
  await key('ArrowUp')
  await act(async () => insertIntoComposer('Now.', { inline: true }))
  await settle()
  await press('queue message')
  expect(sent).toEqual(['Before.', 'Before.', 'Before. Now.'])
  expect(banner()).not.toBeNull()
})

// Prevents: `/compact` taken for the message that starts it.
it('is not used up by /compact', async () => {
  const sendCompactCommand = vi.fn(
    () => new Promise<{ queued: boolean }>(() => {}),
  )
  await open(quiet({ sendCompactCommand }))
  await say('/clear')
  await say('/compact')
  expect(sendCompactCommand).toHaveBeenCalledTimes(1)
  expect(sent).toEqual([])
  expect(banner()).not.toBeNull()
})

// Prevents: a fresh session without its message, which never went out.
it('waits on when its message is turned away before it goes out', async () => {
  mocks.ctx = {
    ...mocks.ctx,
    ensureSession: async () => {
      throw new Error('no session')
    },
  }
  await open(harness(), working)
  await say('/clear')
  await say('What now?')
  expect(sent).toEqual([])
  expect(banner()).not.toBeNull()
  expect(editor()).toContain('What now?')
})

// Prevents: "already loaded" said to an agent that never saw the skill.
it('attaches a skill in full that only the old session had', async () => {
  const messages = [
    ...chat.messages,
    {
      id: 'u1',
      role: 'user' as const,
      content: '/skill:review',
      attachments: [
        { id: 'a', name: '/skill:review', size: 1, type: 'text/x-skill' },
      ],
      createdAt: 2,
    },
  ]
  await open(harness(), { ...working, messages })
  const loaded = () => expand.mock.calls.at(-1)?.[1]
  await say('/skill:review one')
  expect(loaded()).toEqual(new Set(['review']))
  await say('/clear')
  await say('/skill:review two')
  expect(loaded()).toBeUndefined()
  // Also for the next one, while `/clear` still waits in the queue.
  await say('/skill:review three')
  expect(loaded()).toBeUndefined()
})

// Prevents: "nothing to summarize" with a Retry that can't help, for the person
// who picks another agent right after `/clear`.
it('another agent gets an empty chat when nothing was said since', async () => {
  const onStartNewChat = vi.fn()
  const line = {
    id: 'line',
    role: 'system' as const,
    kind: 'compaction' as const,
    cleared: true,
    content: 'New session',
    createdAt: 3,
  }
  const over = { messages: [...chat.messages, line] }
  await open(quiet(), over, undefined, onStartNewChat)
  await press('pick another agent')
  expect(document.body.textContent).not.toContain('a summary of this one')
  const start = [...document.querySelectorAll('button')].find(
    (button) => button.textContent === 'Start new chat',
  )
  await act(async () => start?.click())
  await settle()
  expect(onStartNewChat).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({ text: '', agentProfile: { id: 'reviewer' } }),
  )
})

describe('in a side chat', () => {
  const side = { since: 0, empty: null }
  const inOther = { harness: 'acp-codex' }
  /** The side chat's composer takes no inserts: its draft is what is typed. */
  async function send(text: string, over: Partial<typeof side> & object = {}) {
    draft = text
    await open(quiet(), inOther, { ...side, ...over })
    await press('send message')
  }
  const harnesses = (clear: boolean) =>
    setHarnessCatalogForTests({
      default: 'iii',
      harnesses: [
        {
          ...BUILT_IN_HARNESS,
          capabilities: { ...ALL_HARNESS_CAPABILITIES, clear: !clear },
        },
        {
          ...BUILT_IN_HARNESS,
          id: 'acp-codex',
          name: 'Codex',
          capabilities: { ...ALL_HARNESS_CAPABILITIES, clear },
        },
      ],
    })

  // Prevents: a side chat judged by the harness of new chats.
  it('asks the harness it runs on', async () => {
    harnesses(true)
    await send('/clear')
    expect(banner()).not.toBeNull()
    // Its composer is not on the page's focus bus.
    await press('Keep the current session')
    expect(document.activeElement).toBe(
      host.querySelector('[contenteditable="true"]'),
    )
  })

  // Prevents: a reason that names the wrong harness.
  it('names that harness when it cannot', async () => {
    harnesses(false)
    await send('/clear')
    expect(banner()).toBeNull()
    expect(lastNotice()).toContain("Codex can't start a fresh session")
  })

  // Prevents: "/clear" sent to the agent behind the quote.
  it('is a command beside a quote too, and both are shown', async () => {
    harnesses(true)
    const quote = { messageId: 'e1', text: 'Done.' }
    await send('/clear', { quote } as object)
    expect(sent).toEqual([])
    expect(banner()).not.toBeNull()
    expect(host.textContent).toContain('Done.')
  })
})

/** A goal, in the same chat: what sets one is a message, the rest is not. */
describe('/goal', () => {
  const goal = {
    session_id: 's-1',
    objective: 'All tests pass',
    status: 'active',
    turn: 2,
    max_turns: 25,
    started_at: 1,
  }
  const line = () => host.querySelector('[data-goal]')

  it('goes out as it was written when it sets one', async () => {
    const queueMessage = vi.fn<Queue>(async () => {})
    await open({ queueMessage }, working)
    expect(line()).toBeNull()
    await say('/goal All tests pass')
    expect(queueMessage.mock.calls.map(([text]) => text)).toEqual([
      '/goal All tests pass',
    ])
  })

  it('is shown above the composer, and paused from there', async () => {
    const queueMessage = vi.fn<Queue>(async () => {})
    await open({ queueMessage }, { ...working, sessionMetadata: { goal } })
    expect(line()?.textContent).toContain('Pursuing goal · turn 2 of 25')
    engine.mockClear()
    await press('Pause the goal')
    expect(engine).toHaveBeenCalledWith(
      'harness::send',
      expect.objectContaining({ session_id: 's-1', message: '/goal pause' }),
    )
    // Nothing changed, so the harness tells the chat nothing.
    engine.mockResolvedValueOnce({ goal })
    await say('/goal resume')
    expect(lastNotice()).toMatch(/^Pursuing goal, turn 2 .*: All tests pass$/)
    engine.mockRejectedValueOnce(new Error('the engine is gone'))
    await say('/goal clear')
    expect(lastNotice()).toContain('the engine is gone')
    expect(queueMessage).not.toHaveBeenCalled()
  })

  // Prevents: a goal set for one turn, because nobody can say whether it is met.
  it('says why none can start without a check, and still pauses one', async () => {
    const queueMessage = vi.fn<Queue>(async () => {})
    await open({ queueMessage }, { ...working, sessionMetadata: { goal } })
    act(() =>
      setChatCapabilitiesForTests({ harnesses: true, checkGoals: false }),
    )
    engine.mockClear()
    await say('/goal Another one')
    expect(lastNotice()).toBe(NOBODY_CHECKS)
    await say('/goal resume')
    expect(lastNotice()).toBe(NOBODY_CHECKS)
    expect(queueMessage).not.toHaveBeenCalled()
    expect(engine).not.toHaveBeenCalledWith('harness::send', expect.anything())
    await press('Pause the goal')
    expect(engine).toHaveBeenCalledWith(
      'harness::send',
      expect.objectContaining({ message: '/goal pause' }),
    )
  })

  // Prevents: a waiting goal shown, and sent anew after an edit, as a message.
  it('stands in the queue as it was typed', async () => {
    const queued = [
      { id: 'e_goal', text: 'All tests pass', queuedAt: 1, channel: 'direct' },
    ] as const
    await open(
      { queueMessage: async () => {}, listQueued: async () => [...queued] },
      {
        ...working,
        sessionMetadata: { goal: { ...goal, message_id: 'e_goal' } },
      },
    )
    await vi.waitFor(() => expect(strip()).toEqual(['/goal All tests pass']))
  })

  it('of the chat a fork came from is not shown', async () => {
    const other = { ...goal, session_id: 'other' }
    await open({}, { sessionMetadata: { goal: other } })
    expect(line()).toBeNull()
  })
})
