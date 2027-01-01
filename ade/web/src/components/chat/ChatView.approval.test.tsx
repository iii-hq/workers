// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { ApprovalStreamEvent } from '@/lib/backend/types'
import { insertIntoComposer } from '@/lib/composer-insert'
import {
  applyEntryUpsert,
  applyMessagePatch,
  entrySegments,
} from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'
import type { Conversation, FunctionCallMessage, Message } from '@/types/chat'

/**
 * A call the approval gate holds: its row takes the function and the request
 * from the gate, an answer names the request it is for, and "approve always" is
 * stored in the chat that made the call once the gate took the answer.
 */

type ListProps = {
  onAlwaysAllow?: (
    sessionId: string,
    functionCallId: string,
    functionId: string,
    namespace?: string,
    pendingAt?: number,
  ) => Promise<void>
  onResolveFilesystemAccess?: (
    sessionId: string,
    functionCallId: string,
    action: 'session' | 'deny',
    namespace?: string,
    pendingAt?: number,
  ) => Promise<void>
  onResolveApproval?: (
    sessionId: string,
    functionCallId: string,
    decision: 'allow' | 'deny',
    namespace?: string,
    pendingAt?: number,
  ) => Promise<void>
}
const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  call: null as unknown as ReturnType<typeof vi.fn>,
  /** What the open chat knows of its own grants. */
  ownGrants: [] as string[],
  list: null as unknown as ListProps,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('@/hooks/use-approval-settings', async (importOriginal) => {
  const original =
    await importOriginal<typeof import('@/hooks/use-approval-settings')>()
  return {
    ...original,
    useApprovalSettings: (sessionId: string, enabled?: boolean) => {
      const result = original.useApprovalSettings(sessionId, enabled)
      mocks.ownGrants = result.settings.approved_always.map(
        (entry) => entry.function_id,
      )
      return result
    },
  }
})
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: (props: ListProps) => {
    mocks.list = props
    return null
  },
}))

import { ChatView } from './ChatView'

const MODEL = 'openai::gpt-6-astra'
const row: FunctionCallMessage = {
  id: 'e_a:0',
  role: 'function-call',
  functionId: 'notes::add',
  input: { path: 'a', lines: 5 },
  functionCallId: 'fc-1',
  createdAt: 1,
}
const held = {
  kind: 'fcall-start' as const,
  functionId: 'notes::update',
  input: { path: 'a' },
  pendingApproval: true,
  functionCallId: 'fc-1',
  sessionId: 's-1',
  pendingAt: 1,
}

let root: Root
let host: HTMLDivElement
const append = vi.fn()
const resolveApproval = vi.fn(async () => {})
let deliver: (event: ApprovalStreamEvent) => void
/** The chat's rows as last drawn, and a change to them as the transcript's. */
let drawn: Message[]
let change: (next: (rows: Message[]) => Message[]) => void
const waitingRow = () =>
  drawn.find((m): m is FunctionCallMessage => m.role === 'function-call')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  append.mockReset()
  resolveApproval.mockClear()
  mocks.call = vi.fn(async (id: string, input: { function_id: string }) =>
    id === 'approval::approve-always'
      ? { settings: { mode_set_at: 1, approved_always: [input] } }
      : null,
  )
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
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: true,
  }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20))
  })

const noop = vi.fn()

/** Keeps the rows as `useConversations` does. */
function Chat({
  messages,
  backend,
}: {
  messages: Message[]
  backend: ChatBackend
}) {
  const [rows, setRows] = useState(messages)
  drawn = rows
  change = setRows
  return (
    <ChatView
      conversation={{
        id: 's-1',
        title: 'Chat',
        model: MODEL,
        started: true,
        hydrated: true,
        status: 'idle',
        messages: rows,
        createdAt: 1,
        updatedAt: 2,
      }}
      backend={backend}
      modelOptions={[{ id: MODEL, label: 'Astra' }]}
      catalogLoading={false}
      onUpdateModel={noop}
      onUpdateThinkingLevel={noop}
      onUpdateWorkingDir={noop}
      onAppendMessage={append}
      onPatchMessage={(_, id, patch) =>
        setRows((current) => applyMessagePatch(current, id, patch))
      }
      onCompactConversation={noop}
    />
  )
}

async function open(
  messages: Conversation['messages'],
  backend: Partial<ChatBackend> = {},
) {
  const real = {
    id: 'real',
    resolveApproval,
    watchApprovals: (_: unknown, on: typeof deliver) => {
      deliver = on
      return () => {}
    },
    ...backend,
  } as unknown as ChatBackend
  await act(async () =>
    root.render(
      <TooltipProvider>
        <Chat messages={messages} backend={real} />
      </TooltipProvider>,
    ),
  )
  await settle()
}

const entry = (functionId: string, args: unknown): TranscriptItem => ({
  entry_id: 'e_a',
  message: {
    role: 'assistant',
    content: [
      {
        type: 'function_call',
        id: 'fc-1',
        function_id: functionId,
        arguments: args,
      },
    ],
    stop_reason: 'function_call',
    model: 'm',
    provider: 'p',
    timestamp: 1,
  },
})

/** `before` runs right before the event, with nothing drawn between the two. */
const paths = {
  'the approvals watcher': async (
    messages: Conversation['messages'],
    event: typeof held,
    before = () => {},
  ) => {
    await open(messages)
    await act(async () => {
      before()
      deliver(event)
    })
  },
  'the send stream': async (
    messages: Conversation['messages'],
    event: typeof held,
    before = () => {},
  ) => {
    await open(messages, {
      stream: async function* () {
        // The send itself is drawn at once: the event comes after that.
        await new Promise((resolve) => setTimeout(resolve))
        before()
        yield event
      } as unknown as ChatBackend['stream'],
    })
    await act(async () => insertIntoComposer('Hello', { submit: true }))
    await settle()
  },
}

describe.each(Object.entries(paths))(
  'a gate event through %s',
  (_name, send) => {
    it('puts the held function and request on the existing row', async () => {
      await send([row], held)
      expect(waitingRow()).toMatchObject({
        id: row.id,
        pendingApproval: true,
        functionId: 'notes::update',
        unresolvedTarget: false,
        input: { path: 'a' },
        inputExcerpt: true,
        writtenInput: row.input,
      })
    })

    it('names the hold the row shows, also when the call is held again', async () => {
      await send([row], held)
      expect(waitingRow()?.pendingAt).toBe(1)
      await act(async () =>
        deliver({
          ...held,
          pendingAt: 2,
          filesystemAccess: { requestedRoot: '/data' },
        }),
      )
      expect(waitingRow()).toMatchObject({
        pendingAt: 2,
        filesystemAccess: { requestedRoot: '/data' },
      })
    })

    it('leaves the written request when it is the held one', async () => {
      const path = 'n'.repeat(300)
      await send([{ ...row, functionId: held.functionId, input: { path } }], {
        ...held,
        input: { path: `${'n'.repeat(256)}…` },
      })
      expect(waitingRow()).toMatchObject({
        pendingApproval: true,
        functionId: held.functionId,
        input: { path },
      })
      expect(waitingRow()?.inputExcerpt).toBeUndefined()
    })

    it('leaves the request a revision wrote just before the event', async () => {
      const path = `${'n'.repeat(300)} END`
      const revision = (payload: unknown, writing = {}) =>
        entry('agent_call', { function: held.functionId, payload, ...writing })
      await send(
        entrySegments(revision({ path: 'nnn' }, { _streaming: 'nnn' })),
        { ...held, input: { path: `${'n'.repeat(256)}…` } },
        () => change((rows) => applyEntryUpsert(rows, revision({ path }))),
      )
      expect(waitingRow()).toMatchObject({
        pendingApproval: true,
        input: { path },
      })
      expect(waitingRow()?.inputExcerpt).toBeUndefined()
    })

    /* The transcript doesn't say which part of these arguments was sent. */
    it("shows the gate's copy as it is when the arguments read two ways", async () => {
      const args = { lines: 5, payload: { path: 'n'.repeat(300) } }
      const input = { path: `${'n'.repeat(256)}…` }
      await send(entrySegments(entry(held.functionId, args)), {
        ...held,
        input,
      })
      expect(waitingRow()).toMatchObject({
        pendingApproval: true,
        inputExcerpt: true,
      })
      expect(waitingRow()?.input).toEqual(input)
      expect(waitingRow()?.writtenInput).toEqual(args)
    })

    it('says that a row of its own has only the excerpt', async () => {
      await send([], held)
      expect(append).toHaveBeenCalledWith(
        's-1',
        expect.objectContaining({
          functionId: 'notes::update',
          input: { path: 'a' },
          inputExcerpt: true,
          pendingApproval: true,
          pendingAt: 1,
        }),
      )
    })

    it.each([
      ['a new row', []],
      ['the row the call has already', [row]],
    ])('says on %s what the worker says of it', async (_what, messages) => {
      const says = {
        eachTime: true,
        described: 'Empties the mailbox for good.',
      }
      await send(messages, { ...held, ...says })
      if (messages.length > 0) expect(waitingRow()).toMatchObject(says)
      else
        expect(append).toHaveBeenCalledWith(
          's-1',
          expect.objectContaining({ pendingApproval: true, ...says }),
        )
    })
  },
)

it('answers with the pending_at it is given', async () => {
  await open([])
  await act(async () => {
    await mocks.list.onResolveApproval?.('s-1', 'fc-1', 'deny', 'laptop', 7)
    await mocks.list.onResolveFilesystemAccess?.(
      's-1',
      'fc-1',
      'deny',
      'laptop',
      7,
    )
    await mocks.list.onResolveFilesystemAccess?.(
      's-1',
      'fc-1',
      'session',
      'laptop',
      7,
    )
  })
  expect(resolveApproval.mock.calls).toEqual([
    ['s-1', 'fc-1', 'deny', { namespace: 'laptop', pendingAt: 7 }],
    ['s-1', 'fc-1', 'deny', { pendingAt: 7 }],
    [
      's-1',
      'fc-1',
      'allow',
      { accessDuration: 'session', namespace: 'laptop', pendingAt: 7 },
    ],
  ])
})

describe('approve always', () => {
  const grants = () =>
    mocks.call.mock.calls
      .filter(([id]) => id === 'approval::approve-always')
      .map(([, input]) => input)
  const chats = [
    ['the open chat', 's-1', ['state::list']],
    ['a sub-agent', 's-child', []],
  ] as const

  it.each(chats)(
    'on a call of %s is stored in the chat that made it, once the answer counted',
    async (_, sessionId, ownGrants) => {
      await open([])
      let granted = -1
      resolveApproval.mockImplementationOnce(async () => {
        granted = grants().length
      })
      await act(async () =>
        mocks.list.onAlwaysAllow?.(
          sessionId,
          'fc-1',
          'state::list',
          'laptop',
          7,
        ),
      )
      expect(granted).toBe(0)
      expect(grants()).toEqual([
        {
          session_id: sessionId,
          function_id: 'state::list',
          namespace: 'laptop',
        },
      ])
      expect(resolveApproval).toHaveBeenCalledExactlyOnceWith(
        sessionId,
        'fc-1',
        'allow',
        { namespace: 'laptop', pendingAt: 7 },
      )
      expect(mocks.ownGrants).toEqual(ownGrants)
    },
  )

  it.each(chats)(
    'on a call of %s stores nothing when the answer decided nothing',
    async (_, sessionId) => {
      await open([])
      resolveApproval.mockRejectedValueOnce(new Error('no longer waiting'))
      await act(async () => {
        await expect(
          mocks.list.onAlwaysAllow?.(sessionId, 'fc-1', 'state::list'),
        ).rejects.toThrow('no longer waiting')
      })
      expect(grants()).toEqual([])
      expect(mocks.ownGrants).toEqual([])
      expect(append).toHaveBeenCalledExactlyOnceWith(
        's-1',
        expect.objectContaining({
          tone: 'warn',
          content:
            '“approve always” was not saved for state::list: no longer waiting',
        }),
      )
    },
  )

  it.each(chats)(
    'on a call of %s says so when the call ran and the rule was not saved',
    async (_, sessionId) => {
      vi.spyOn(console, 'error').mockImplementation(() => {})
      await open([])
      mocks.call.mockRejectedValue(new Error('the gate is away'))
      await act(async () =>
        mocks.list.onAlwaysAllow?.(sessionId, 'fc-1', 'state::list'),
      )
      expect(resolveApproval).toHaveBeenCalledOnce()
      expect(mocks.ownGrants).toEqual([])
      expect(append).toHaveBeenCalledExactlyOnceWith(
        's-1',
        expect.objectContaining({
          tone: 'warn',
          content:
            '“approve always” was not saved for state::list: the gate is away',
        }),
      )
    },
  )
})
