// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ApprovalStreamEvent, ChatBackend } from '@/lib/backend/types'
import type { Conversation, FunctionCallMessage } from '@/types/chat'

/** What a held call brings from the gate reaches the row that shows it. */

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
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.ctx = {
    conversations: [],
    connectionState: 'connected',
    approvalGateAvailable: true,
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => '',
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

const noop = vi.fn()
const held: ApprovalStreamEvent = {
  kind: 'fcall-start',
  functionId: 'mail::send',
  input: {},
  pendingApproval: true,
  functionCallId: 'fc-1',
  sessionId: 's-1',
  eachTime: true,
  described: 'Empties the mailbox for good.',
}
const brought = {
  eachTime: held.eachTime,
  described: held.described,
}
const row: FunctionCallMessage = {
  id: 'row-1',
  role: 'function-call',
  functionId: 'mail::send',
  input: {},
  running: true,
  functionCallId: 'fc-1',
  createdAt: 1,
}

it.each([
  ['a new row', []],
  ['the row the call has already', [row]],
])('puts it on %s', async (_what, messages) => {
  let send = (_event: ApprovalStreamEvent) => {}
  const onAppendMessage = vi.fn()
  const onPatchMessage = vi.fn()
  const backend = {
    id: 'real',
    watchApprovals: (_opts: unknown, onEvent: typeof send) => {
      send = onEvent
      return noop
    },
  } as unknown as ChatBackend
  const chat: Conversation = {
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
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={chat}
          backend={backend}
          modelOptions={[]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={onAppendMessage}
          onPatchMessage={onPatchMessage}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
  await act(async () => send(held))
  if (messages.length > 0) {
    expect(onPatchMessage).toHaveBeenCalledWith(
      's-1',
      'row-1',
      expect.objectContaining(brought),
    )
  } else {
    expect(onAppendMessage).toHaveBeenCalledWith(
      's-1',
      expect.objectContaining(brought),
    )
  }
})
