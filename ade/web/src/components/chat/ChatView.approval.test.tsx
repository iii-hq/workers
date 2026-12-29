// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { ApprovalStreamEvent } from '@/lib/backend/types'
import { insertIntoComposer } from '@/lib/composer-insert'
import { entrySegments } from '@/lib/sessions/entry-mapper'
import type { Conversation, FunctionCallMessage } from '@/types/chat'

/**
 * A call the approval gate holds: its row takes the function and the request
 * from the gate, and "approve always" is stored in the chat that made the
 * call.
 */

type ListProps = {
  onAlwaysAllow?: (
    sessionId: string,
    functionCallId: string,
    functionId: string,
    namespace?: string,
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
}

let root: Root
let host: HTMLDivElement
const append = vi.fn()
const patch = vi.fn()
const resolveApproval = vi.fn(async () => {})
let deliver: (event: ApprovalStreamEvent) => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  append.mockReset()
  patch.mockReset()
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

async function open(
  messages: Conversation['messages'],
  backend: Partial<ChatBackend> = {},
) {
  const noop = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{
            id: 's-1',
            title: 'Chat',
            model: MODEL,
            started: true,
            hydrated: true,
            status: 'idle',
            messages,
            createdAt: 1,
            updatedAt: 2,
          }}
          backend={
            {
              id: 'real',
              resolveApproval,
              watchApprovals: (_: unknown, on: typeof deliver) => {
                deliver = on
                return () => {}
              },
              ...backend,
            } as unknown as ChatBackend
          }
          modelOptions={[{ id: MODEL, label: 'Astra' }]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={append}
          onPatchMessage={patch}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}

const paths = {
  'the approvals watcher': async (
    messages: Conversation['messages'],
    event: typeof held,
  ) => {
    await open(messages)
    await act(async () => deliver(event))
  },
  'the send stream': async (
    messages: Conversation['messages'],
    event: typeof held,
  ) => {
    await open(messages, {
      stream: async function* () {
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
      expect(patch).toHaveBeenCalledWith(
        's-1',
        row.id,
        expect.objectContaining({
          pendingApproval: true,
          functionId: 'notes::update',
          unresolvedTarget: false,
          input: { path: 'a' },
          inputExcerpt: true,
          writtenInput: row.input,
        }),
      )
    })

    it('leaves the written request when it is the held one', async () => {
      const path = 'n'.repeat(300)
      await send([{ ...row, functionId: held.functionId, input: { path } }], {
        ...held,
        input: { path: `${'n'.repeat(256)}…` },
      })
      const sent = patch.mock.calls.find(([, id]) => id === row.id)?.[2]
      expect(sent).toMatchObject({
        pendingApproval: true,
        functionId: held.functionId,
      })
      expect(sent).not.toHaveProperty('input')
      expect(sent).not.toHaveProperty('inputExcerpt')
    })

    /* The transcript doesn't say which part of these arguments was sent. */
    it("shows the gate's copy as it is when the arguments read two ways", async () => {
      const args = { lines: 5, payload: { path: 'n'.repeat(300) } }
      const [written] = entrySegments({
        entry_id: 'e_a',
        message: {
          role: 'assistant',
          content: [
            {
              type: 'function_call',
              id: 'fc-1',
              function_id: held.functionId,
              arguments: args,
            },
          ],
          stop_reason: 'function_call',
          model: 'm',
          provider: 'p',
          timestamp: 1,
        },
      })
      const input = { path: `${'n'.repeat(256)}…` }
      await send([written], { ...held, input })
      const sent = patch.mock.calls.find(([, id]) => id === written.id)?.[2]
      expect(sent).toMatchObject({ pendingApproval: true, inputExcerpt: true })
      expect(sent.input).toEqual(input)
      expect(sent.writtenInput).toEqual(args)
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
        }),
      )
    })
  },
)

describe('approve always', () => {
  const grants = () =>
    mocks.call.mock.calls
      .filter(([id]) => id === 'approval::approve-always')
      .map(([, input]) => input)

  it.each([
    ['the open chat', 's-1', ['state::list']],
    ['a sub-agent', 's-child', []],
  ])(
    'on a call of %s is stored in the chat that made it',
    async (_, sessionId, ownGrants) => {
      await open([])
      let grantedFirst = false
      resolveApproval.mockImplementationOnce(async () => {
        grantedFirst = grants().length === 1
      })
      await act(async () =>
        mocks.list.onAlwaysAllow?.(sessionId, 'fc-1', 'state::list', 'laptop'),
      )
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
        { namespace: 'laptop' },
      )
      expect(grantedFirst).toBe(true)
      expect(mocks.ownGrants).toEqual(ownGrants)
    },
  )

  it.each([
    ['the open chat', 's-1'],
    ['a sub-agent', 's-child'],
  ])(
    'leaves a call of %s waiting when its grant is not stored',
    async (_, sessionId) => {
      vi.spyOn(console, 'error').mockImplementation(() => {})
      await open([])
      mocks.call.mockRejectedValue(new Error('the gate is away'))
      await act(async () => {
        await expect(
          mocks.list.onAlwaysAllow?.(sessionId, 'fc-1', 'state::list'),
        ).rejects.toThrow('the gate is away')
      })
      expect(resolveApproval).not.toHaveBeenCalled()
      expect(mocks.ownGrants).toEqual([])
    },
  )
})
