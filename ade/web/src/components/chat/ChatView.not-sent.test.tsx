// @vitest-environment jsdom
import type { LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend, ChatStreamOptions } from '@/lib/backend'
import { type ChatSkills, chatSkills } from '@/lib/chat-skills'
import { attachToComposer, insertIntoComposer } from '@/lib/composer-insert'
import { offSkillRows, setDynamicSlashEntries } from '@/lib/slash-commands'
import type { Attachment, Conversation, Message } from '@/types/chat'

/**
 * A message that could not be sent is back in the composer, with its files,
 * and the chat says why. Driven through the composer the chat really mounts:
 * text and files arrive over the insert bus, the button sends.
 */

const mocks = vi.hoisted(() => ({
  skills: undefined as ChatSkills | undefined,
  ctx: null as Record<string, unknown> | null,
}))
vi.mock('@/hooks/use-chat-skills', () => ({
  useChatSkills: () => mocks.skills,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (fn: string) =>
      fn === 'directory::skills::get'
        ? { id: 'review', title: 'Review', body: 'Read the patch.' }
        : null,
  }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import type { PageCommand, PageCommandsApi } from '@/types/injectable-ui'
import { ChatView } from './ChatView'
import { loadEditorText } from './LexicalShell'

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

let root: Root
let host: HTMLDivElement
let draft: { text?: string; attachments?: Attachment[] }
let said: Message[]
let settled: boolean[]

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  draft = {}
  said = []
  settled = []
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => draft.text,
    setDraftText: (_id: string, text: string) => {
      draft.text = text
    },
    getDraftAttachments: () => draft.attachments,
    setDraftAttachments: (_id: string, attachments: Attachment[]) => {
      draft.attachments = attachments
    },
    settleUnsentMessage: (
      _id: string,
      messageId: string,
      { keepRow }: { keepRow: boolean },
    ) => {
      settled.push(keepRow)
      if (!keepRow) said = said.filter((m) => m.id !== messageId)
    },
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
  mocks.skills = undefined
  setDynamicSlashEntries(null)
  host.remove()
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20))
  })

let commands: PageCommand[]
const register: PageCommandsApi['register'] = (rows) => {
  commands.push(...rows)
  return () => {
    commands = commands.filter((command) => !rows.includes(command))
  }
}

async function open(conversation: Conversation, backend: Partial<ChatBackend>) {
  const noop = vi.fn()
  commands = []
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={{ id: 'mock', ...backend } as unknown as ChatBackend}
          modelOptions={[{ id: MODEL, label: 'Astra' }]}
          catalogLoading={false}
          commands={{ register } as PageCommandsApi}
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

const editor = () => {
  const element = host.querySelector<HTMLElement>('[contenteditable="true"]')
  if (!element) throw new Error('the chat shows no editor')
  return element
}
async function write(text: string, file?: string) {
  await act(async () => insertIntoComposer(text))
  if (file) await act(async () => attachToComposer([new File(['x'], file)]))
  // Reading a file takes as long as it takes.
  if (file) {
    await act(async () =>
      vi.waitFor(() => expect(files()).toContain(file), { timeout: 10_000 }),
    )
  }
  await settle()
  expect(editor().textContent).toContain(text)
}
async function send() {
  await act(async () =>
    host
      .querySelector<HTMLElement>(
        '[aria-label="send message"], [aria-label="queue message"]',
      )
      ?.click(),
  )
  await settle()
}
const notices = () =>
  said.filter((m) => m.role === 'system').map((m) => m.content)
const asks = () => said.filter((m) => m.role === 'user').map((m) => m.content)
const files = () => draft.attachments?.map((a) => a.name)

it('without a model, the message is still in the composer', async () => {
  const stream = vi.fn(async function* () {})
  await open({ ...chat, model: null, messages: [] }, { stream })
  await write('A long question', 'plan.txt')
  await send()
  expect(stream).not.toHaveBeenCalled()
  expect(editor().textContent).toContain('A long question')
  expect(editor().textContent).toContain('plan.txt')
  expect(files()).toEqual(['plan.txt'])
  expect(notices().join()).toContain('select a model')
})

const working = { ...chat, status: 'working' as const }

const review = 'Please /skill:review'
async function writeReview() {
  // The `/` menu opens on it and measures itself; jsdom has neither.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  await act(async () => insertIntoComposer(review))
  await settle()
  expect(draft.text).toBe(review)
}
function pickReview() {
  const entries = [
    { command: '/skill:review', description: '', skill: 'review' },
  ]
  setDynamicSlashEntries(entries)
  mocks.skills = chatSkills({
    chatId: chat.id,
    project: { skills: { review: false }, servers: {} },
    general: { skills: {}, servers: {} },
    write: vi.fn(),
  })
  offSkillRows('review', entries, mocks.skills)[0].onPick?.()
}

// Prevents: a later paste reusing a pick made for the previous message.
it('sends the picked skill once and explains why the same words go alone next time', async () => {
  const stream = vi.fn<ChatBackend['stream']>(async function* () {})
  pickReview()
  await open(chat, { id: 'real', stream })
  await writeReview()
  await send()
  await writeReview()
  await send()
  expect(stream.mock.calls.map(([text]) => text)).toEqual([review, review])
  expect(stream.mock.calls[0][2]?.attachedBlocks).toEqual([
    expect.stringContaining('Read the patch.'),
  ])
  expect(stream.mock.calls[1][2]?.attachedBlocks).toBeUndefined()
  expect(notices().join()).toContain('/skill:review went out as plain words')
})

// Prevents: a send beside the draft borrowing or spending its pick.
it('leaves the pick with the draft when another page sends now', async () => {
  const stream = vi.fn<ChatBackend['stream']>(async function* () {})
  pickReview()
  await open(chat, { id: 'real', stream })
  await writeReview()
  await act(async () => insertIntoComposer(review, { submit: true }))
  await settle()
  await send()
  expect(
    stream.mock.calls.map(([, , opts]) => opts?.attachedBlocks?.length),
  ).toEqual([undefined, 1])
})

// Prevents: an edit or a Stop losing the pick when it takes a message back.
it('keeps the pick through a queued edit and a Stop, then uses it up', async () => {
  const queueMessage = vi.fn<NonNullable<ChatBackend['queueMessage']>>(
    async () => {},
  )
  pickReview()
  await open(working, {
    id: 'real',
    queueMessage,
    removeQueued: async () => true,
    abortRun: async () => {},
  })
  await writeReview()
  await send()
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="Edit"]')?.click(),
  )
  await settle()
  expect(editor().textContent).toContain('review')
  await write('today')
  await send()
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="stop generating"]')?.click(),
  )
  await settle()
  expect(editor().textContent).toContain('today')
  await send()
  await writeReview()
  await send()
  expect(
    queueMessage.mock.calls.map(([, , opts]) => opts?.attachedBlocks?.length),
  ).toEqual([1, 1, 1, undefined])
})

// Prevents: a new chat losing the pick when creating its session fails.
it('returns the pick with a refused first send', async () => {
  const stream = vi.fn<ChatBackend['stream']>(async function* () {})
  const ensureSession = vi
    .fn()
    .mockRejectedValueOnce(new Error('down'))
    .mockResolvedValue(undefined)
  if (mocks.ctx) mocks.ctx.ensureSession = ensureSession
  pickReview()
  await open({ ...chat, draft: true, messages: [] }, { id: 'real', stream })
  await writeReview()
  await send()
  expect(notices().join()).toContain('could not create the session')
  expect(editor().textContent).toContain('review')
  await send()
  expect(stream.mock.calls[0][2]?.attachedBlocks).toEqual([
    expect.stringContaining('Read the patch.'),
  ])
})

it('a message the queue refuses is back in the composer, and says why', async () => {
  // The browser SDK rejects with the wire error, not an Error.
  const queueMessage = vi.fn().mockRejectedValue({
    code: 'refused',
    message: 'the queue is full',
  })
  await open(working, { queueMessage })
  await write('And the plums', 'plan.txt')
  await send()
  expect(queueMessage).toHaveBeenCalledOnce()
  expect(editor().textContent).toContain('And the plums')
  expect(editor().textContent).toContain('plan.txt')
  expect(files()).toEqual(['plan.txt'])
  expect(notices().join()).toContain('the queue is full')
})

it('what was typed meanwhile and the refused message are both kept', async () => {
  let refuse: (error: Error) => void = () => {}
  const queueMessage = vi.fn(
    () =>
      new Promise<void>((_resolve, reject) => {
        refuse = reject
      }),
  )
  await open(working, { queueMessage })
  await write('And the plums', 'plan.txt')
  await send()
  expect(editor().textContent).not.toContain('And the plums')
  await write('Something new', 'new.txt')
  await act(async () => refuse(new Error('down')))
  await settle()
  expect(draft.text).toBe('And the plums\n\nSomething new')
  expect(files()?.sort()).toEqual(['new.txt', 'plan.txt'])
  expect(editor().textContent).toMatch(
    /plan\.txt.*Something new.*new\.txt|And the plums.*plan\.txt.*new\.txt.*Something new/,
  )
})

it('a file goes back to its place in the sentence', async () => {
  await open(working, {
    queueMessage: vi.fn().mockRejectedValue(new Error('down')),
  })
  await write('compare', 'plan.txt')
  await act(async () => insertIntoComposer('with the garden', { inline: true }))
  await settle()
  const before = editor().textContent
  expect(before).toMatch(/compare.*plan\.txt.*with the garden/)
  await send()
  expect(editor().textContent?.trim()).toBe(before?.trim())
  // The place was for this once: the text can change from here on.
  expect(draft.attachments?.[0]).not.toHaveProperty('offset')
})

it('a message the queue took although the call failed is not offered again', async () => {
  // The answer was lost, not the message.
  const queueMessage = vi.fn<NonNullable<ChatBackend['queueMessage']>>(
    async () => {
      throw new Error('timed out')
    },
  )
  const hasMessage = vi.fn(async () => true)
  draft.text = 'And the plums'
  await open(working, { queueMessage, hasMessage })
  await send()
  const id = queueMessage.mock.calls[0]?.[2]?.messageId
  expect(hasMessage).toHaveBeenCalledExactlyOnceWith('s-1', `e_idem_${id}`)
  expect(editor().textContent).not.toContain('And the plums')
  expect(notices().join()).toContain('your message arrived')
})

it('when nobody can tell whether it arrived, the message is back and the notice says so', async () => {
  draft.text = 'And the plums'
  await open(working, {
    queueMessage: vi.fn().mockRejectedValue(new Error('timed out')),
    hasMessage: async () => undefined,
  })
  await send()
  expect(editor().textContent).toContain('And the plums')
  expect(notices().join()).toContain('It may have arrived')
  // The chat stops waiting, but the row stays: it may be a real one.
  expect(settled).toEqual([true])
})

describe('a message that may have arrived, and did', () => {
  /** Sent, its answer lost, and in the harness's queue after all. */
  async function queuedUnsure(file?: string) {
    let queued: { id: string; text: string }[] = []
    let ring = () => {}
    if (!file) draft.text = 'And the plums'
    await open(working, {
      queueMessage: vi.fn(async (text, _model, options) => {
        queued = [...queued, { id: `e_idem_${options?.messageId}`, text }]
        throw new Error('timed out')
      }),
      hasMessage: async () => undefined,
      listQueued: async () => queued,
      onQueuedMessage: (_id: string, listener: () => void) => {
        ring = listener
        return () => {}
      },
      removeQueued: vi.fn(async (_session: string, id: string) => {
        const had = queued.some((row) => row.id === id)
        queued = queued.filter((row) => row.id !== id)
        return had
      }),
      abortRun: vi.fn(async () => {}),
    } as unknown as Partial<ChatBackend>)
    if (file) await write('And the plums', file)
    await send()
    expect(notices().join()).toContain('It may have arrived')
    await act(async () => ring())
    await settle()
    return {
      ring: () => act(async () => ring()),
      queued: () => queued.length,
    }
  }
  async function rewrite(text: string) {
    const { __lexicalEditor } = editor() as unknown as {
      __lexicalEditor: LexicalEditor
    }
    await act(async () => loadEditorText(__lexicalEditor, text))
    await settle()
  }
  /** Escape: with a copy in the composer its button sends, it does not stop. */
  const stop = async () => {
    await act(async () => {
      for (const command of commands) {
        if (command.id === 'stop') command.run?.()
      }
    })
    await settle()
  }
  const times = (text: string) => (draft.text ?? '').split(text).length - 1
  const back = 'It is back in the composer'

  it('comes back with its file when its copy was deleted and Stop unqueues it', async () => {
    const { queued } = await queuedUnsure('plan.txt')
    await rewrite('')
    expect(files()).toEqual([])
    await stop()
    expect(queued()).toBe(0)
    expect(editor().textContent).toContain('And the plums')
    expect(files()).toEqual(['plan.txt'])
    expect(notices().join()).toContain(back)
  })

  it.each(['And the plums', 'First: And the plums\nand more'])(
    'does not come back a second time while its copy still stands there: %j',
    async (typed) => {
      const { queued } = await queuedUnsure()
      await rewrite(typed)
      await stop()
      expect(queued()).toBe(0)
      expect(draft.text).toBe(typed)
      expect(notices().join()).toContain(back)
    },
  )

  it('comes back once when its copy was sent again and Stop unqueues both', async () => {
    const { ring, queued } = await queuedUnsure()
    await send()
    await ring()
    await settle()
    expect(queued()).toBe(2)
    await rewrite('')
    await stop()
    expect(queued()).toBe(0)
    expect(times('And the plums')).toBe(1)
  })
})

it('a Stop while the queue is refusing brings the message back once', async () => {
  let refuse: (error: Error) => void = () => {}
  const removeQueued = vi.fn(async () => true)
  draft.text = 'And the plums'
  await open(working, {
    queueMessage: () =>
      new Promise<void>((_resolve, reject) => {
        refuse = reject
      }),
    removeQueued,
    abortRun: vi.fn(async () => {}),
  })
  await send()
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="stop generating"]')?.click(),
  )
  await settle()
  expect(removeQueued).toHaveBeenCalledOnce()
  expect(draft.text).toBe('And the plums')
  await act(async () => refuse(new Error('stopped')))
  await settle()
  expect(draft.text).toBe('And the plums')
})

it('a Stop that answers after the refusal does not show the message as sent', async () => {
  let refuse: (error: Error) => void = () => {}
  let answer: (removed: boolean) => void = () => {}
  draft.text = 'And the plums'
  await open(working, {
    queueMessage: () =>
      new Promise<void>((_resolve, reject) => {
        refuse = reject
      }),
    removeQueued: () =>
      new Promise<boolean>((resolve) => {
        answer = resolve
      }),
    abortRun: vi.fn(async () => {}),
  })
  await send()
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="stop generating"]')?.click(),
  )
  await act(async () => refuse(new Error('stopped')))
  await settle()
  await act(async () => answer(false))
  await settle()
  expect(draft.text).toBe('And the plums')
  expect(asks()).toEqual([])
})

const refusal = {
  kind: 'stop-reason',
  reason: 'error',
  message: 'harness::send failed — made-up refusal',
}
const streamOf = (...events: object[]) =>
  vi.fn(async function* () {
    yield* events
  }) as unknown as ChatBackend['stream']

it('a message refused in an idle chat is back in the composer, and only there', async () => {
  await open(chat, {
    stream: streamOf(refusal, { kind: 'assistant-end' }),
    hasMessage: async () => false,
  })
  await write('Second thought', 'plan.txt')
  await send()
  expect(editor().textContent).toContain('Second thought')
  expect(files()).toEqual(['plan.txt'])
  expect(asks()).toEqual([])
  expect(notices().join()).toContain('made-up refusal')
  // A failure card would count as a turn, and the next send would leave out
  // the agent and prompt chosen for a first one.
  expect(said.map((m) => m.role === 'system' && m.kind)).not.toContain(
    'turn-failure',
  )
})

it('a message an idle chat did get, though the call failed, is not offered again', async () => {
  draft.text = 'Second thought'
  await open(chat, {
    stream: streamOf(refusal, { kind: 'assistant-end' }),
    hasMessage: async () => true,
  })
  await send()
  expect(editor().textContent).not.toContain('Second thought')
  expect(asks()).toEqual(['Second thought'])
})

it('a refusal that comes after a Stop still brings the message back', async () => {
  let refuse: (error: Error) => void = () => {}
  draft.text = 'Second thought'
  await open(chat, {
    abortRun: vi.fn(async () => {}),
    stream: vi.fn(async function* (
      _text: string,
      _model: string,
      options?: ChatStreamOptions,
    ) {
      refuse = (error) => options?.onSendFailed?.(error)
      await new Promise<void>((resolve) =>
        options?.signal?.addEventListener('abort', () => resolve()),
      )
    }) as unknown as ChatBackend['stream'],
  })
  await send()
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="stop generating"]')?.click(),
  )
  await settle()
  expect(editor().textContent).not.toContain('Second thought')
  await act(async () => refuse(new Error('made-up refusal')))
  await settle()
  expect(editor().textContent).toContain('Second thought')
  expect(notices().join()).toContain('made-up refusal')
})

it('a turn that failed after its message arrived leaves the composer empty', async () => {
  draft.text = 'Second thought'
  await open(chat, {
    stream: streamOf(
      { kind: 'stop-reason', reason: 'error', message: 'provider is down' },
      { kind: 'assistant-end' },
    ),
  })
  await send()
  expect(editor().textContent).not.toContain('Second thought')
})

it('a refused /compact keeps its guidance in the composer', async () => {
  draft.text = '/compact keep the ticket ids'
  await open(chat, {
    sendCompactCommand: vi.fn().mockRejectedValue(new Error('down')),
  })
  await send()
  expect(editor().textContent).toContain('keep the ticket ids')
  expect(asks()).toEqual([])
})

it('a /compact the harness did take is not offered again', async () => {
  draft.text = '/compact keep the ticket ids'
  await open(chat, {
    sendCompactCommand: vi.fn().mockRejectedValue(new Error('timed out')),
    hasMessage: async () => true,
  })
  await send()
  expect(editor().textContent).not.toContain('keep the ticket ids')
})

it('the caret stays in the composer when a message comes back', async () => {
  let refuse: (error: Error) => void = () => {}
  draft.text = 'And the plums'
  await open(working, {
    queueMessage: () =>
      new Promise<void>((_resolve, reject) => {
        refuse = reject
      }),
  })
  await send()
  const before = editor()
  before.focus()
  await act(async () => refuse(new Error('down')))
  await settle()
  expect(editor()).not.toBe(before)
  expect(document.activeElement).toBe(editor())
})

it('a message that comes back does not take the caret from somebody writing elsewhere', async () => {
  // A desktop, where opening a chat puts the caret in its composer.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: /hover|pointer/.test(query),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  let refuse: (error: Error) => void = () => {}
  draft.text = 'And the plums'
  await open(working, {
    queueMessage: () =>
      new Promise<void>((_resolve, reject) => {
        refuse = reject
      }),
  })
  await settle()
  expect(document.activeElement).toBe(editor())
  await send()
  const elsewhere = document.body.appendChild(document.createElement('input'))
  elsewhere.focus()
  await act(async () => refuse(new Error('down')))
  await settle()
  expect(editor().textContent).toContain('And the plums')
  expect(document.activeElement).toBe(elsewhere)
  elsewhere.remove()
})
