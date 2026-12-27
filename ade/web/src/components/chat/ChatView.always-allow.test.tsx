// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation, FunctionCallMessage } from '@/types/chat'

/**
 * The palette offers "always" only for the one call that waits, and only when
 * its card does. Driven through the cards the chat really renders.
 */

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))

import type { PageCommand, PageCommandsApi } from '@/types/injectable-ui'
import { ChatView } from './ChatView'

let root: Root
let commands: PageCommand[]

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  commands = []
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => undefined,
    setDraftText: vi.fn(),
    getDraftAttachments: () => undefined,
    setDraftAttachments: vi.fn(),
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const register: PageCommandsApi['register'] = (rows) => {
  commands.push(...rows)
  return () => {
    commands = commands.filter((command) => !rows.includes(command))
  }
}

const waiting = (
  id: string,
  more: Partial<FunctionCallMessage> = {},
): FunctionCallMessage => ({
  id: `e_${id}:0`,
  role: 'function-call',
  functionId: 'mail::send',
  input: {},
  createdAt: 1,
  pendingApproval: true,
  sessionId: 's-1',
  functionCallId: id,
  ...more,
})

async function offered(messages: FunctionCallMessage[]) {
  const noop = vi.fn()
  const conversation: Conversation = {
    id: 's-1',
    title: 'Chat',
    model: null,
    hydrated: true,
    started: true,
    status: 'idle',
    messages,
    createdAt: 1,
    updatedAt: 2,
  }
  const backend = { id: 'real', resolveApproval: async () => {} }
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={backend as unknown as ChatBackend}
          modelOptions={[]}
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
  const cards = document.querySelectorAll('[data-approval-actions]')
  expect(cards).toHaveLength(messages.length)
  const { enabled } =
    commands.find((command) => command.id === 'always-allow') ?? {}
  return typeof enabled === 'function' ? enabled() : enabled
}

it.each([
  ['one ordinary call waits', [waiting('a')], true],
  [
    'the one that waits asks each time',
    [waiting('a', { eachTime: true })],
    false,
  ],
  ['two calls wait', [waiting('a'), waiting('b')], false],
  [
    'an ordinary one waits beside one that asks each time',
    [waiting('a'), waiting('b', { eachTime: true })],
    false,
  ],
])('when %s', async (_when, messages, expected) => {
  expect(await offered(messages)).toBe(expected)
})
