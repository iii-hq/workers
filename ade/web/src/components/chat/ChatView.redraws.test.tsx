// @vitest-environment jsdom
import { $getRoot, getNearestEditorFromDOMNode } from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation, Message as MessageType } from '@/types/chat'

const { drawn, ctx } = vi.hoisted(() => ({
  /** `list` for the message list, else the id of the message drawn. */
  drawn: [] as string[],
  ctx: {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: { kind: 'ready' },
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: () => {},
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
  useConversationsCtxOptional: () => ctx,
}))
vi.mock('./ChatAside', async (original) => ({
  ...(await original<object>()),
  ChatAside: () => null,
}))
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

const show = (conversation: Conversation) =>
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
