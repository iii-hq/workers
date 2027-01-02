// @vitest-environment jsdom
import { $getRoot, getNearestEditorFromDOMNode } from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { replaceLiveDraft } from '@/lib/live-drafts'
import type {
  Attachment,
  Conversation,
  Message as MessageType,
} from '@/types/chat'

const { drawn, given, ctx } = vi.hoisted(() => ({
  /** `list` or `composer`, else the id of the message drawn. */
  drawn: [] as string[],
  /** What the composer was last drawn with. */
  given: {} as ComponentProps<typeof import('./Composer')['Composer']>,
  ctx: {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: { kind: 'ready' },
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: (_id: string, _text: string): unknown => undefined,
    setDraftAttachments: (_id: string): unknown => undefined,
    setSystemPrompt: () => {},
    setAgentProfile: () => {},
    setMemoryBank: () => {},
    setSessionMetadata: () => {},
    shellAvailable: false,
    worktreeAvailable: false,
    approvalGateAvailable: false,
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (original) => ({
  ...(await original<object>()),
  // The store hands out a new object on every word.
  useConversationsCtxOptional: () => ({ ...ctx }),
}))
vi.mock('./ChatAside', async (original) => ({
  ...(await original<object>()),
  ChatAside: () => null,
}))
vi.mock('./Composer', async (original) => {
  const actual = await original<typeof import('./Composer')>()
  return {
    ...actual,
    Composer: (props: ComponentProps<typeof actual.Composer>) => {
      drawn.push('composer')
      Object.assign(given, props)
      return <actual.Composer {...props} />
    },
  }
})
vi.mock('./MessageList', async (original) => {
  const actual = await original<typeof import('./MessageList')>()
  return {
    ...actual,
    MessageList: (props: ComponentProps<typeof actual.MessageList>) => {
      drawn.push('list')
      return <actual.MessageList {...props} />
    },
  }
})
vi.mock('./Message', async (original) => {
  const actual = await original<typeof import('./Message')>()
  return {
    ...actual,
    Message: (props: ComponentProps<typeof actual.Message>) => {
      drawn.push(props.message.id)
      return <actual.Message {...props} />
    },
  }
})

import { ChatView } from './ChatView'

const backend = {
  id: 'real',
  resolveApproval: async () => {},
} as unknown as ChatBackend
const mutate = () => {}
const history: MessageType[] = [
  { id: 'u1', role: 'user', content: 'Look at it', createdAt: 1 },
  {
    id: 'c1',
    role: 'function-call',
    functionId: 'shell::run',
    functionCallId: 'fc_1',
    sessionId: 's_1',
    input: { command: 'ls' },
    output: { ok: true },
    createdAt: 2,
  },
  {
    id: 'a1',
    role: 'assistant',
    content: 'Done.',
    stopReason: 'end',
    createdAt: 3,
  },
  { id: 'u2', role: 'user', content: 'And now?', createdAt: 4 },
]
const chat = (content: string): Conversation => ({
  id: 's_1',
  title: 'A chat',
  model: null,
  started: true,
  hydrated: true,
  status: 'working',
  messages: [
    ...history,
    { id: 'live', role: 'assistant', content, streaming: true, createdAt: 5 },
  ],
  createdAt: 1,
  updatedAt: 2,
})

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const show = (
  conversation: Conversation,
  commands?: ComponentProps<typeof ChatView>['commands'],
  extra?: Partial<ComponentProps<typeof ChatView>>,
) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={backend}
          modelOptions={[]}
          catalogLoading={false}
          onUpdateModel={mutate}
          onUpdateThinkingLevel={mutate}
          onUpdateWorkingDir={mutate}
          onAppendMessage={mutate}
          onPatchMessage={mutate}
          onCompactConversation={mutate}
          commands={commands}
          {...extra}
        />
      </TooltipProvider>,
    ),
  )
const tick = () =>
  act(() => new Promise<void>((resolve) => setTimeout(resolve, 50)))

it('a reply being written draws only its own row', async () => {
  await show(chat('One'))
  await tick()
  await show(chat('One two'))
  await tick()
  drawn.length = 0
  await show(chat('One two three'))
  await show(chat('One two three four'))
  expect(drawn).toContain('live')
  expect(drawn.filter((id) => id !== 'list' && id !== 'live')).toEqual([])
})

it("a reply being written leaves the pane's palette rows alone", async () => {
  const commands = { register: vi.fn(() => () => {}) }
  await show(chat('One'), commands)
  await tick()
  commands.register.mockClear()
  await show(chat('One two'), commands)
  await show(chat('One two three'), commands)
  expect(commands.register).not.toHaveBeenCalled()
})

it('a file that a composer which is gone was still reading joins the newer draft', async () => {
  const file = (id: string): Attachment => ({
    id,
    name: `${id}.txt`,
    type: 'text/plain',
    size: 1,
    file: new File(['x'], `${id}.txt`),
  })
  const before = { ...ctx }
  const saved: string[][] = []
  const save = (_id: string, files: Attachment[]) =>
    saved.push(files.map(({ id }) => id))
  Object.assign(ctx, {
    getDraftAttachments: () => [file('newer')],
    setDraftAttachments: save,
  })
  await show(chat('One'))
  await tick()
  const gone = given.onAttachmentsChange
  // Another tab wrote in this chat: a new composer takes its draft up.
  await act(async () => replaceLiveDraft('s_1', 'Newer words'))
  await tick()
  const newest = given.onAttachmentsChange
  expect(newest).not.toBe(gone)
  saved.length = 0
  act(() => gone?.([file('older'), file('late')], { reason: 'attach' }))
  expect(saved).toEqual([['newer', 'older', 'late']])
  saved.length = 0
  act(() => given.onAttachmentsChange?.([file('own')], { reason: 'attach' }))
  expect(saved).toEqual([['own']])
  Object.assign(ctx, before)
})

it('keeps draft positions and counts edits but not hydration as use', async () => {
  const onUsed = vi.fn()
  const save = vi.spyOn(ctx, 'setDraftText')
  try {
    await show(chat('One'), undefined, { onUsed })
    await tick()
    act(() => given.onAttachmentsChange?.([], { reason: 'hydrate' }))
    expect(onUsed).not.toHaveBeenCalled()
    const places = new Map([['file', 2]])
    act(() => given.onTextChange?.('hi', places))
    expect(save).toHaveBeenCalledWith('s_1', 'hi', places)
    expect(onUsed).toHaveBeenCalledTimes(1)
    act(() => given.onAttachmentsChange?.([], { reason: 'attach' }))
    expect(onUsed).toHaveBeenCalledTimes(2)
  } finally {
    save.mockRestore()
  }
})

it('a kept composer saves what is typed through the newest store', async () => {
  await show(chat('One'))
  await tick()
  const saved: string[] = []
  const before = ctx.setDraftText
  ctx.setDraftText = (id, text) => saved.push(`${id}: ${text}`)
  drawn.length = 0
  await show(chat('One two'))
  expect(drawn).not.toContain('composer')
  const editor = getNearestEditorFromDOMNode(
    host.querySelector('[aria-label="message composer"]'),
  )
  await act(async () =>
    editor?.update(() => $getRoot().selectEnd().insertText('hi'), {
      discrete: true,
    }),
  )
  ctx.setDraftText = before
  expect(saved).toEqual(['s_1: hi'])
})

it('a kept composer keeps files through the newest store, and stops its chat', async () => {
  const did: string[] = []
  const stoppable = {
    ...backend,
    abortRun: async (id: string) => void did.push(`stops ${id}`),
  } as unknown as ChatBackend
  const before = ctx.setDraftAttachments
  const use = (name: string) => {
    ctx.setDraftAttachments = (id) => did.push(`${name}: files of ${id}`)
  }
  use('old')
  await show(chat('One'), undefined, { backend: stoppable })
  await tick()
  drawn.length = 0
  use('new')
  await show(chat('One two'), undefined, { backend: stoppable })
  expect(drawn).not.toContain('composer')
  await act(async () => given.onAttachmentsChange?.([], { reason: 'edit' }))
  await act(async () => given.onStop?.())
  ctx.setDraftAttachments = before
  expect(did).toEqual(['new: files of s_1', 'stops s_1'])
})

it('typing in the composer leaves the message list alone', async () => {
  await show(chat('One'))
  await tick()
  const input = host.querySelector<HTMLElement>(
    '[aria-label="message composer"]',
  )
  const editor = getNearestEditorFromDOMNode(input)
  if (!input || !editor) throw new Error('no composer')
  // The first letter turns "stop" into "send", as in the console.
  const type = (text: string) =>
    act(async () =>
      editor.update(() => $getRoot().selectEnd().insertText(text), {
        discrete: true,
      }),
    )
  await type('a')
  await tick()
  drawn.length = 0
  for (const letter of ' draft') await type(letter)
  await tick()
  expect(input.textContent).toBe('a draft')
  expect(drawn).toEqual([])
})
