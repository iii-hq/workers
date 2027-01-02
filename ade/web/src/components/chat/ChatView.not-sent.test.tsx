// @vitest-environment jsdom
import type { LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { KeptWorkspace } from '@/components/workspace/kept-workspaces'
import type { ChatBackend, ChatStreamOptions } from '@/lib/backend'
import { attachToComposer, insertIntoComposer } from '@/lib/composer-insert'
import type { Attachment, Conversation, Message } from '@/types/chat'

/**
 * A message that could not be sent is back in the composer, with its files,
 * and the chat says why. Driven through the composer the chat really mounts:
 * text and files arrive over the insert bus, the button sends.
 */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  /** What a send waits for before it goes, when set. */
  preparing: null as Promise<void> | null,
  /** What reading a picked file waits for, when set. */
  reading: null as Promise<void> | null,
  hydrate: vi.fn(),
}))
vi.mock('@/lib/attachments/draft-hydrate', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  hydrateDraftAttachments: mocks.hydrate,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('@/lib/attachments', async (importOriginal) => {
  const real = await importOriginal<typeof import('@/lib/attachments')>()
  return {
    ...real,
    expandAttachments: async (
      ...given: Parameters<typeof real.expandAttachments>
    ) => {
      await mocks.preparing
      return real.expandAttachments(...given)
    },
  }
})
vi.mock('@/lib/attachments/from-files', async (importOriginal) => {
  const real =
    await importOriginal<typeof import('@/lib/attachments/from-files')>()
  return {
    ...real,
    attachmentsFromFiles: async (files: File[]) => {
      await mocks.reading
      return real.attachmentsFromFiles(files)
    },
  }
})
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
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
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
    saveDraftNow: async () => true,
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
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** 20 ms of the chat's own time, however long that takes here. */
const settle = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(20)
  })

let commands: PageCommand[]
const register: PageCommandsApi['register'] = (rows) => {
  commands.push(...rows)
  return () => {
    commands = commands.filter((command) => !rows.includes(command))
  }
}

async function open(
  conversation: Conversation,
  backend: Partial<ChatBackend>,
  onUsed?: () => void,
  shown = true,
) {
  const noop = vi.fn()
  commands = []
  await act(async () =>
    root.render(
      <TooltipProvider>
        <KeptWorkspace shown={shown}>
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
            onUsed={onUsed}
          />
        </KeptWorkspace>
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

it('fetches the bytes of a file that gets its stored copy later', async () => {
  const chip = { id: 'c1', name: 'plan.txt', size: 1, type: 'text/plain' }
  const file = new File(['x'], chip.name, { type: chip.type })
  mocks.hydrate.mockResolvedValue(new Map([[chip.id, { file }]]))
  const real = { id: 'real' } as unknown as Partial<ChatBackend>
  draft.attachments = [chip]
  await open({ ...chat, draftAttachments: draft.attachments }, real)
  expect(mocks.hydrate).not.toHaveBeenCalled()
  // Its session took it over: stored, and without its bytes here.
  draft.attachments = [{ ...chip, attachmentId: 'at-1' }]
  await open({ ...chat, draftAttachments: draft.attachments }, real)
  expect(mocks.hydrate).toHaveBeenCalledTimes(1)
  expect(draft.attachments?.[0].file).toBe(file)
  // Nothing is left to fetch.
  await open({ ...chat, draftAttachments: draft.attachments }, real)
  expect(mocks.hydrate).toHaveBeenCalledTimes(1)
})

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

describe('a chat says that somebody uses it', () => {
  // The editor measures its caret, and its menu itself; jsdom does neither.
  beforeEach(() => {
    Range.prototype.getBoundingClientRect ??= () => new DOMRect()
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    )
  })

  it('not for what it was opened with', async () => {
    draft = {
      text: 'from yesterday\n\n- one\n- two  ',
      attachments: [{ id: 'f', name: 'plan.txt', size: 1, type: 'text/plain' }],
    } as typeof draft
    const used = vi.fn()
    await open(chat, {}, used)
    await act(async () => editor().focus())
    await settle()
    expect(editor().textContent).toContain('from yesterday')
    expect(used).not.toHaveBeenCalled()
  })

  it.each([
    'steps\n1. a\n1. b',
    'see\n* one\n* two',
    '# A\n\n> *b* and __c__',
    '```\nlet a = 1',
  ])('nor when it comes back in other marks: %j', async (text) => {
    draft = { text }
    const used = vi.fn()
    await open(chat, {}, used)
    await act(async () => editor().focus())
    await settle()
    expect(used).not.toHaveBeenCalled()
    await write('and more')
    expect(used).toHaveBeenCalled()
  })

  it.each(['2', '?', '+', '-', '#', '192.168.1.10'])(
    'but when they add %s to a restored one',
    async (text) => {
      draft = { text: '1. pears\n\nand plums' }
      const used = vi.fn()
      await open(chat, {}, used)
      await act(async () => insertIntoComposer(text, { inline: true }))
      await settle()
      expect(used).toHaveBeenCalled()
    },
  )

  it.each([' *', '*', '\n'])(
    'also when all they add to a restored one is %j',
    async (text) => {
      draft = { text: 'from yesterday' }
      const used = vi.fn()
      await open(chat, {}, used)
      await act(async () => insertIntoComposer(text, { inline: true }))
      await settle()
      expect(used).toHaveBeenCalled()
    },
  )

  it('nor when the same draft was changed in another pane', async () => {
    draft = { text: 'from yesterday' }
    const used = vi.fn()
    await open(chat, {}, used)
    draft.text = 'from yesterday, and today'
    await act(async () => editor().focus())
    await settle()
    expect(used).not.toHaveBeenCalled()
  })

  it.each(['half a thought', '/', '2', '192.168.1.10'])(
    'once they write or paste: %s',
    async (text) => {
      const used = vi.fn()
      await open(chat, {}, used)
      await write(text)
      expect(used).toHaveBeenCalled()
    },
  )

  it('once they attach a file', async () => {
    const used = vi.fn()
    await open(chat, {}, used)
    await act(async () => attachToComposer([new File(['x'], 'plan.txt')]))
    await act(async () =>
      vi.waitFor(() => expect(files()).toContain('plan.txt')),
    )
    expect(used).toHaveBeenCalled()
  })

  it('once they send what was restored, also while the chat still loads', async () => {
    draft = { text: 'from yesterday' }
    const used = vi.fn()
    const stream = vi.fn(async function* () {})
    await open(
      { ...chat, hydrated: false, messages: [] },
      { id: 'real', stream },
      used,
    )
    expect(used).not.toHaveBeenCalled()
    await send()
    expect(used).toHaveBeenCalledOnce()
    // It waits in the composer until the chat is there.
    expect(stream).not.toHaveBeenCalled()
    expect(editor().textContent).toContain('from yesterday')
  })

  it('before what they send is on its way', async () => {
    draft = { text: 'from yesterday' }
    const seen: string[] = []
    await open(
      working,
      {
        queueMessage: vi.fn(async () => {
          seen.push('queued')
        }) as never,
      },
      () => seen.push('used'),
    )
    expect(seen).toEqual([])
    await send()
    expect(seen[0]).toBe('used')
    expect(seen).toContain('queued')
  })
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

it('coming back after the turn does not show a queued message as sent', async () => {
  const backend = { queueMessage: vi.fn(async () => {}) }
  draft.text = 'And the plums'
  await open(working, backend)
  await send()
  expect(backend.queueMessage).toHaveBeenCalledOnce()
  await open(working, backend, undefined, false)
  // Meanwhile the turn ends, and the message was taken out of the queue.
  await open(chat, backend)
  expect(asks()).toEqual([])
})

it('nor one that was still being prepared as the chat was left', async () => {
  let ready = () => {}
  mocks.preparing = new Promise((resolve) => {
    ready = resolve
  })
  // Only a real one prepares files.
  const backend = { id: 'real', queueMessage: vi.fn(async () => {}) } as const
  await open(working, backend)
  await write('And the plums', 'plan.txt')
  await send()
  expect(backend.queueMessage).not.toHaveBeenCalled()
  await open(working, backend, undefined, false)
  await act(async () => ready())
  await settle()
  mocks.preparing = null
  // It goes all the same; the chat only learns of it from the harness.
  expect(backend.queueMessage).toHaveBeenCalledOnce()
  await open(chat, backend)
  expect(asks()).toEqual([])
})

it('a file whose message is refused while its chat is left is there on return', async () => {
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
  expect(queueMessage).toHaveBeenCalledOnce()
  await open(working, { queueMessage }, undefined, false)
  await act(async () => refuse(new Error('the queue is full')))
  await settle()
  expect(files()).toEqual(['plan.txt'])
  await open(working, { queueMessage })
  expect(files()).toEqual(['plan.txt'])
  expect(editor().textContent).toContain('And the plums')
  expect(editor().textContent).toContain('plan.txt')
})

it('nor does one that was still being read then replace it', async () => {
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
  let read = () => {}
  mocks.reading = new Promise((resolve) => {
    read = resolve
  })
  await act(async () => attachToComposer([new File(['x'], 'late.txt')]))
  await open(working, { queueMessage }, undefined, false)
  await act(async () => refuse(new Error('the queue is full')))
  await act(async () => read())
  await settle()
  mocks.reading = null
  expect(files()).toEqual(['plan.txt', 'late.txt'])
  await open(working, { queueMessage })
  expect(files()?.sort()).toEqual(['late.txt', 'plan.txt'])
  expect(editor().textContent).toContain('plan.txt')
  expect(editor().textContent).toContain('late.txt')
})
