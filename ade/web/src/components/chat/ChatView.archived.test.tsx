// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { insertIntoComposer } from '@/lib/composer-insert'
import { tellListFailure } from '@/lib/list-failure'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/conversations-context', async (original) => ({
  ...(await original<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('@/lib/list-failure', () => ({ tellListFailure: vi.fn() }))
vi.mock('./ChatAside', async (original) => ({
  ...(await original<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (original) => ({
  ...(await original<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const chat: Conversation = {
  id: 's-1',
  title: 'Chat',
  model: MODEL,
  started: true,
  hydrated: true,
  status: 'done',
  messages: [{ id: 'e1', role: 'assistant', content: 'Done.', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

let root: Root
let host: HTMLDivElement
let order: string[]

/** Whether a request of this session is one of the open chat's. */
let asksHere: (approval: {
  session_id: string
  session_metadata?: Record<string, unknown>
}) => boolean

async function open(
  archived: boolean,
  result: object | null | Promise<object>,
  below: Conversation[] = [],
) {
  mocks.ctx = {
    conversations: [],
    conversationRecords: [chat, ...below],
    approvalGateAvailable: below.length > 0,
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => undefined,
    setDraftText: () => {},
    getDraftAttachments: () => undefined,
    setDraftAttachments: () => {},
    archivedConversations: {
      chats: archived ? [chat] : [],
      below: [],
      set: async (id: string, to: boolean) => {
        order.push(`${to ? 'archive' : 'unarchive'} ${id}`)
        return result
      },
    },
  }
  const noop = vi.fn()
  const backend = {
    // Only the real one has requests to watch.
    id: below.length > 0 ? 'real' : 'mock',
    stream: () => {
      order.push('send')
      return (async function* () {})()
    },
    watchApprovals: (filter: { approvalSessionMatcher: typeof asksHere }) => {
      asksHere = filter.approvalSessionMatcher
      return () => {}
    },
  } as unknown as ChatBackend
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={chat}
          backend={backend}
          modelOptions={[{ id: MODEL, label: 'Astra' }]}
          catalogLoading={false}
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
}

async function writeIn(...args: Parameters<typeof open>) {
  await open(...args)
  await act(async () => insertIntoComposer('one more thing'))
  await act(async () => new Promise((resolve) => setTimeout(resolve, 20)))
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="send message"]')?.click(),
  )
  await act(async () => new Promise((resolve) => setTimeout(resolve, 20)))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.mocked(tellListFailure).mockClear()
  order = []
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('takes a chat out of the archive when a message goes into it', async () => {
  // The message doesn't wait for the answer.
  await writeIn(true, new Promise<object>(() => {}))
  expect(order).toEqual(['unarchive s-1', 'send'])
  expect(tellListFailure).not.toHaveBeenCalled()
})

it('sends the message all the same when that fails, and says so', async () => {
  await writeIn(true, { archived: true, error: new Error('offline') })
  expect(order).toEqual(['unarchive s-1', 'send'])
  expect(vi.mocked(tellListFailure).mock.calls[0]?.[0]).toContain('offline')
})

it('leaves any other chat alone', async () => {
  await writeIn(false, null)
  expect(order).toEqual(['send'])
})

it('knows the requests of a sub-agent’s sub-agent as its own', async () => {
  await open(true, null, [{ ...chat, id: 'child', parentId: 's-1' }])
  const of = (parent_session_id: string) =>
    asksHere({ session_id: 'below', session_metadata: { parent_session_id } })
  expect(of('child')).toBe(true)
  expect(of('elsewhere')).toBe(false)
})
