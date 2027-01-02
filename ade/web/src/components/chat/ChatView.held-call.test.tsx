// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  appendMessageToConversation,
  mergeHydratedConversation,
} from '@/hooks/use-conversations'
import type { ChatBackend } from '@/lib/backend'
import type { ApprovalStreamEvent } from '@/lib/backend/types'
import {
  applyEntryUpsert,
  applyMessagePatch,
  transcriptToMessages,
} from '@/lib/sessions/entry-mapper'
import { callKey } from '@/lib/sessions/held-calls'
import type { TranscriptItem } from '@/lib/sessions/types'
import type { Conversation, Message } from '@/types/chat'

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
    getDraftText: () => undefined,
    getDraftAttachments: () => undefined,
    setDraftText: vi.fn(),
    setDraftAttachments: vi.fn(),
    saveDetails: vi.fn(),
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: true,
  }),
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const CHAT = 'console-1'

const reply: TranscriptItem = {
  entry_id: 'e_1',
  message: {
    role: 'assistant',
    content: [
      {
        type: 'function_call',
        id: 'fc_1',
        function_id: 'shell::exec',
        arguments: { command: 'npm run build' },
      },
    ],
    stop_reason: 'function_call',
    model: 'm',
    provider: 'p',
    timestamp: 2,
  },
}

/** What the gate holds, and the chat's ear for what it says. */
let held: ApprovalStreamEvent[] = []
let say: (event: ApprovalStreamEvent) => void = () => {}
let starts = 0
/** Like the real one: whoever starts to listen first hears what is held, and
 * that this is all. */
const watchApprovals: ChatBackend['watchApprovals'] = (_opts, onEvent) => {
  say = onEvent
  // A chat that listens again and again would never come to rest.
  if (++starts > 20) throw new Error('the chat keeps asking the gate')
  for (const event of held) onEvent(event)
  onEvent({
    kind: 'approvals-listed',
    held: new Map(held.length > 0 ? [[callKey(CHAT, 'fc_1'), 't_1']] : []),
  })
  return () => {}
}
const waits: ApprovalStreamEvent = {
  kind: 'fcall-start',
  functionId: 'shell::exec',
  input: { command: 'npm run build' },
  pendingApproval: true,
  functionCallId: 'fc_1',
  sessionId: CHAT,
  pendingAt: 5,
}

let chat: Conversation
let change: (next: (c: Conversation) => Conversation) => void
const backend = {
  id: 'real',
  stream: vi.fn(),
  watchApprovals,
} as unknown as ChatBackend

// The same functions on every draw, as the page has them: the chat listens to
// the gate again when they change, and hears what is held again.
const noop = vi.fn()
const NO_MODELS: [] = []
const append = (_id: string, m: Message) =>
  change((now) => appendMessageToConversation(now, m))
const patch = (
  _id: string,
  messageId: string,
  next: Parameters<typeof applyMessagePatch>[2],
) =>
  change((now) => ({
    ...now,
    messages: applyMessagePatch(now.messages, messageId, next),
  }))

/** The chat over the same state changes the page makes. */
function Page({ start }: { start: Conversation }) {
  const [c, set] = useState(start)
  chat = c
  change = set
  return (
    <ChatView
      conversation={c}
      backend={backend}
      modelOptions={NO_MODELS}
      catalogLoading={false}
      onUpdateModel={noop}
      onUpdateThinkingLevel={noop}
      onUpdateWorkingDir={noop}
      onAppendMessage={append}
      onPatchMessage={patch}
      onCompactConversation={noop}
    />
  )
}

const read = () =>
  change((c) =>
    mergeHydratedConversation(c, [reply], [], {
      hasMore: false,
      oldestEntryId: 'e_1',
    }),
  )
const calls = () =>
  chat.messages.flatMap((m) =>
    m.role === 'function-call'
      ? [{ id: m.id, waits: m.pendingApproval === true }]
      : [],
  )

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  held = [waits]
  starts = 0
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const open = (over: Partial<Conversation> = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <Page
          start={{
            id: CHAT,
            title: 'a chat',
            model: 'm',
            messages: [],
            status: 'working',
            hydrated: false,
            started: true,
            createdAt: 1,
            updatedAt: 1,
            ...over,
          }}
        />
      </TooltipProvider>,
    ),
  )

it('asks once, also after the chat was read, and read again', async () => {
  await open()
  expect(calls()).toHaveLength(1)
  await act(async () => read())
  expect(calls()).toEqual([{ id: 'e_1:0', waits: true }])
  await act(async () => change((c) => ({ ...c, hydrated: false })))
  await act(async () => read())
  expect(calls()).toEqual([{ id: 'e_1:0', waits: true }])
})

it('stops asking when the call was decided out of sight', async () => {
  await open()
  await act(async () => read())
  held = []
  await act(async () => change((c) => ({ ...c, hydrated: false })))
  await act(async () => read())
  expect(calls()).toEqual([{ id: 'e_1:0', waits: false }])
})

it('asks once when reply and gate come within one redraw', async () => {
  held = []
  await open({ hydrated: true })
  await act(async () => {
    change((c) => ({
      ...c,
      messages: applyEntryUpsert(c.messages, reply, {
        sessionId: CHAT,
        working: true,
      }),
    }))
    say(waits)
  })
  expect(calls()).toEqual([{ id: 'e_1:0', waits: true }])
})

it('asks although a finished call of an earlier turn had the same id', async () => {
  const items: TranscriptItem[] = [
    reply,
    {
      entry_id: 'e_2',
      message: {
        role: 'function_result',
        function_call_id: 'fc_1',
        function_id: 'shell::exec',
        content: [{ type: 'text', text: 'done' }],
        details: null,
        is_error: false,
        timestamp: 3,
      },
    },
    {
      entry_id: 'e_3',
      message: {
        role: 'user',
        content: [{ type: 'text', text: 'again' }],
        timestamp: 4,
      },
    },
  ]
  held = []
  await open({ hydrated: true, messages: transcriptToMessages(items, CHAT) })
  // The gate's word is here first, then the reply it is about.
  await act(async () => say(waits))
  expect(calls().map((c) => c.waits)).toEqual([false, true])
  await act(async () =>
    change((c) => ({
      ...c,
      messages: applyEntryUpsert(
        c.messages,
        { ...reply, entry_id: 'e_4' },
        { sessionId: CHAT, working: true },
      ),
    })),
  )
  expect(calls()).toEqual([
    { id: 'e_1:0', waits: false },
    { id: 'e_4:0', waits: true },
  ])
  await act(async () =>
    say({
      kind: 'fcall-approval-cleared',
      functionCallId: 'fc_1',
      sessionId: CHAT,
      running: true,
    }),
  )
  expect(calls().map((c) => c.waits)).toEqual([false, false])
  // And the other way round: the reply is here already.
  await act(async () => say(waits))
  expect(calls()).toEqual([
    { id: 'e_1:0', waits: false },
    { id: 'e_4:0', waits: true },
  ])
})

it('does not ask again when the word comes after the result', async () => {
  held = []
  await open({
    hydrated: true,
    messages: transcriptToMessages([reply], CHAT).map((m) =>
      m.role === 'function-call' ? { ...m, output: { ok: true } } : m,
    ),
  })
  await act(async () => say(waits))
  expect(calls()).toEqual([{ id: 'e_1:0', waits: false }])
})
