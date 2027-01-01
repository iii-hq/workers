// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { uploadAttachments } from '@/lib/attachments/store'
import type { ChatBackend, ChatStreamOptions } from '@/lib/backend'
import { chatSendsSettled } from '@/lib/chat-sends'
import { insertIntoComposer } from '@/lib/composer-insert'
import type { Attachment, Conversation } from '@/types/chat'

/**
 * A message counts as under way from the moment the composer is empty until
 * the harness has it or it is back in the draft: a chat that moves to another
 * window waits for exactly that (`lib/chat-sends.ts`).
 */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/attachments/store', async (original) => ({
  ...(await original<typeof import('@/lib/attachments/store')>()),
  uploadAttachments: vi.fn(),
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

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  draft = {}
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
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}

async function write(text: string) {
  await act(async () => insertIntoComposer(text))
  await settle()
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
const underWay = async () => !(await chatSendsSettled('s-1', 5))
/** Escape: the button may send by now. */
const stop = async () => {
  await act(async () => {
    for (const command of commands) if (command.id === 'stop') command.run?.()
  })
  await settle()
}

it('is under way until the queue has it', async () => {
  let take = () => {}
  await open(
    { ...chat, status: 'working' },
    { queueMessage: () => new Promise((resolve) => (take = resolve)) },
  )
  expect(await underWay()).toBe(false)
  await write('And the plums')
  await send()
  expect(draft.text).toBe('')
  expect(await underWay()).toBe(true)
  await act(async () => take())
  expect(await underWay()).toBe(false)
})

it('is over once the words are back in the draft', async () => {
  let refuse: (error: Error) => void = () => {}
  await open(
    { ...chat, status: 'working' },
    {
      queueMessage: () =>
        new Promise((_resolve, reject) => {
          refuse = reject
        }),
    },
  )
  await write('And the plums')
  await send()
  let back: string | undefined
  const waited = chatSendsSettled('s-1', 5_000).then(() => {
    back = draft.text
  })
  await act(async () => {
    refuse(new Error('down'))
    await waited
  })
  expect(back).toBe('And the plums')
})

it('is over when the harness has it, not when the turn ends', async () => {
  let options: ChatStreamOptions | undefined
  await open(chat, {
    stream: async function* (_text, _model, opts) {
      options = opts
      await new Promise((resolve) =>
        opts?.signal?.addEventListener('abort', resolve),
      )
      yield* []
    },
  })
  await write('And the plums')
  await send()
  expect(await underWay()).toBe(true)
  await act(async () => options?.onSendEnded?.(null))
  expect(await underWay()).toBe(false)
  await stop()
})

it('is still under way after a Stop, until it failed or arrived', async () => {
  let options: ChatStreamOptions | undefined
  await open(chat, {
    stream: async function* (_text, _model, opts) {
      options = opts
      await new Promise((resolve) =>
        opts?.signal?.addEventListener('abort', resolve),
      )
      yield* []
    },
  })
  await write('And the plums')
  await send()
  await stop()
  expect(await underWay()).toBe(true)
  await act(async () => options?.onSendEnded?.(new Error('down')))
  expect(await underWay()).toBe(false)
  expect(draft.text).toBe('And the plums')
})

it.each([
  ['is over', false],
  ['is over, once back, when nobody can tell whether it arrived', undefined],
])('a Stop after the failure: %s', async (_what, arrived) => {
  let refuse: (error: Error) => void = () => {}
  let look: (arrived: boolean | undefined) => void = () => {}
  await open(chat, {
    stream: async function* (_text, _model, opts) {
      const error = await new Promise<Error>((resolve) => {
        refuse = resolve
      })
      // Without a Stop the stream says it as well.
      opts?.onSendEnded?.(error)
      yield {
        kind: 'stop-reason',
        reason: 'error',
        message: `harness::send failed — ${error.message}`,
      }
    },
    hasMessage: () => new Promise((resolve) => (look = resolve)),
    abortRun: async () => {},
  })
  await write('And the plums')
  await send()
  await act(async () => refuse(new Error('down')))
  await settle()
  // Whether it arrived after all takes a while to find out.
  await stop()
  expect(await underWay()).toBe(true)
  await act(async () => look(arrived))
  await settle()
  expect(await underWay()).toBe(false)
  expect(draft.text).toBe('And the plums')
})

it('a queued message is under way while Stop takes it back', async () => {
  let removed: (gone: boolean) => void = () => {}
  await open(
    { ...chat, status: 'working' },
    {
      queueMessage: async () => {},
      removeQueued: () =>
        new Promise<boolean>((resolve) => {
          removed = resolve
        }),
      abortRun: async () => {},
    },
  )
  await write('And the plums')
  await send()
  await stop()
  expect(await underWay()).toBe(true)
  await act(async () => removed(true))
  expect(await underWay()).toBe(false)
  expect(draft.text).toBe('And the plums')
})

it('an answer that waits beside the draft is under way until it is sent', async () => {
  const sent: string[] = []
  const backend: Partial<ChatBackend> = {
    id: 'real',
    // biome-ignore lint/correctness/useYield: the turn says nothing.
    stream: async function* (text, _model, opts) {
      sent.push(text)
      opts?.onSendEnded?.(null)
    },
  }
  await open({ ...chat, hydrated: false }, backend)
  await write('And the plums')
  await act(async () => insertIntoComposer('Yes, do it', { submit: true }))
  await settle()
  expect(sent).toEqual([])
  expect(await underWay()).toBe(true)
  await open(chat, backend)
  expect(sent).toEqual(['Yes, do it'])
  expect(await underWay()).toBe(false)
})

it('a queued message says nothing of a file that was stored with it', async () => {
  const file = (id: string): Attachment => ({
    id,
    name: `${id}.csv`,
    size: 1,
    type: 'text/csv',
    file: new File(['x'], `${id}.csv`),
    notInDraft: 'the disk is full',
  })
  draft.attachments = [file('stored'), file('refused')]
  vi.mocked(uploadAttachments).mockResolvedValueOnce({
    blocks: [],
    uploaded: [{ id: 'stored', attachmentId: 'a_1', name: 'stored.csv' }],
    failures: [{ name: 'refused.csv', reason: 'the disk is full' }],
  })
  await open(
    { ...chat, status: 'working' },
    {
      id: 'real',
      queueMessage: async () => {},
      removeQueued: async () => true,
    },
  )
  const marked = () =>
    [...document.querySelectorAll('[data-not-in-draft]')].map((chip) =>
      chip.textContent?.replace('not saved', ''),
    )
  expect(marked()).toEqual(['stored.csv', 'refused.csv'])
  await write('And the plums')
  await send()
  expect(marked()).toEqual([])
  // Back in the composer, to be edited.
  await act(async () =>
    document.querySelector<HTMLElement>('[aria-label="Edit"]')?.click(),
  )
  await settle()
  expect(document.body.textContent).toContain('stored.csv')
  expect(marked()).toEqual(['refused.csv'])
})

it('returns a held answer on Stop and releases its window guard once', async () => {
  const queueMessage = vi.fn(async () => {})
  await open({ ...chat, hydrated: false }, { id: 'real', queueMessage })
  await write('My draft')
  await act(async () => insertIntoComposer('The held answer', { submit: true }))
  expect(await underWay()).toBe(true)
  await stop()
  expect(draft.text).toContain('My draft')
  expect(draft.text?.match(/The held answer/g)).toHaveLength(1)
  expect(await underWay()).toBe(false)
  await open(chat, { id: 'real', queueMessage })
  expect(queueMessage).not.toHaveBeenCalled()
  expect(draft.text?.match(/The held answer/g)).toHaveLength(1)
})

it('protects the first draft before clearing it and waits for the queue', async () => {
  const order: string[] = []
  mocks.ctx = {
    ...mocks.ctx,
    beginFirstSend: () => order.push('first send'),
    setDraftText: (_id: string, text: string) => {
      if (text === '') order.push('cleared')
      draft.text = text
    },
  }
  let take = () => {}
  await open(
    { ...chat, draft: true, status: 'working' },
    { queueMessage: () => new Promise((resolve) => (take = resolve)) },
  )
  await write('The first message')
  order.length = 0
  await send()
  expect(order.slice(0, 2)).toEqual(['first send', 'cleared'])
  expect(await underWay()).toBe(true)
  await act(async () => take())
  expect(await underWay()).toBe(false)
})
