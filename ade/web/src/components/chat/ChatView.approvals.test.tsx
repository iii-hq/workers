// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  type TurnSourceEvent,
  translateTurnSource,
} from '@/lib/backend/translate'
import type {
  ApprovalStreamEvent,
  ChatBackend,
  StreamEvent,
} from '@/lib/backend/types'
import type { Conversation, Message } from '@/types/chat'
import type {
  PendingApprovalRecord,
  PendingResolvedEvent,
} from '@/types/iii-agent-event'

const seen = vi.hoisted(() => ({
  /** The functions the chat called on the engine. */
  calls: [] as string[],
  submit: undefined as
    | ((payload: { text: string; attachments: [] }) => Promise<void>)
    | undefined,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (id: string) => {
      seen.calls.push(id)
      throw new Error('no engine in tests')
    },
  }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => {
  const ctx = {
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
    setDraftText: () => {},
    setDraftAttachments: () => {},
    saveDetails: () => {},
    shellAvailable: false,
    worktreeAvailable: false,
    memoryAvailable: false,
    approvalGateAvailable: true,
  }
  return {
    ...(await importOriginal<object>()),
    useConversationsCtxOptional: () => ctx,
  }
})
vi.mock('./Composer', () => ({
  Composer: (props: { onSubmit: typeof seen.submit }) => {
    seen.submit = props.onSubmit
    return <textarea />
  },
}))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))

import { ChatView } from './ChatView'

let hear: (event: ApprovalStreamEvent) => void = () => {}
/** The events of the running turn, and what wakes the stream that reads them. */
const turn = { events: [] as StreamEvent[], wake: () => {} }
const resolve = vi.fn(
  async (
    ..._answer: Parameters<NonNullable<ChatBackend['resolveApproval']>>
  ) => {},
)
const backend = {
  id: 'real',
  async *stream() {
    for (;;) {
      for (const event of turn.events.splice(0)) yield event
      await new Promise<void>((done) => {
        turn.wake = done
      })
    }
  },
  contextUsage: async () => null,
  resolveApproval: resolve,
  watchApprovals: (_opts: unknown, onEvent: typeof hear) => {
    hear = onEvent
    return () => {}
  },
} as unknown as ChatBackend

const conversation: Conversation = {
  id: 's_9',
  title: 'Clean the build',
  model: 'ade::chosen',
  status: 'idle',
  hydrated: true,
  started: true,
  messages: [{ id: 'e_u1', role: 'user', content: 'Go', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 2,
}

function Chat() {
  const [messages, setMessages] = useState<Message[]>(conversation.messages)
  const noop = () => {}
  return (
    <TooltipProvider>
      <ChatView
        conversation={{ ...conversation, messages }}
        backend={backend}
        modelOptions={[{ id: 'ade::chosen', label: 'Chosen model' }]}
        catalogLoading={false}
        onUpdateModel={noop}
        onUpdateThinkingLevel={noop}
        onUpdateWorkingDir={noop}
        onAppendMessage={(_id, message) =>
          setMessages((all) => [...all, message])
        }
        onPatchMessage={(_id, id, patch) =>
          setMessages((all) =>
            all.map((m) =>
              m.id === id
                ? ({
                    ...m,
                    ...(typeof patch === 'function' ? patch(m) : patch),
                  } as Message)
                : m,
            ),
          )
        }
        onCompactConversation={noop}
      />
    </TooltipProvider>
  )
}

let root: Root
let host: HTMLDivElement
beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  localStorage.clear()
  resolve.mockClear()
  seen.calls = []
  turn.events = []
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root.render(<Chat />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

/** What the gate says, all of it before the screen is drawn again. */
const tell = (...sources: TurnSourceEvent[]) =>
  act(async () => {
    for (const event of sources.flatMap(translateTurnSource))
      hear(event as ApprovalStreamEvent)
  })
/** The same, heard by the stream of a running turn. */
const tellTurn = (...sources: TurnSourceEvent[]) =>
  act(async () => {
    turn.events.push(...sources.flatMap(translateTurnSource))
    turn.wake()
    await new Promise((done) => setTimeout(done, 0))
  })
const call = {
  session_id: 's_9',
  turn_id: 't_1',
  function_call_id: 'c_1',
  function_id: 'shell::fs::rm',
}
const held = (
  pending_at: number,
  more: Partial<PendingApprovalRecord> = {},
): TurnSourceEvent => ({
  kind: 'approval-created',
  record: {
    ...call,
    arguments_excerpt: { path: `/tmp/${pending_at}` },
    pending_at,
    expires_at: 9_999,
    ...more,
  },
})
const ended = (
  hold: Pick<PendingResolvedEvent, 'pending_at' | 'resolved_at'>,
): TurnSourceEvent => ({
  kind: 'approval-resolved',
  event: { ...call, outcome: 'allow', ...hold },
})
const button = (label: string) =>
  [...document.querySelectorAll('button')].find(
    (each) => each.textContent?.trim() === label && !each.disabled,
  )
const press = (label: string) =>
  act(async () => {
    const found = button(label)
    if (!found) throw new Error(`no "${label}" to press`)
    found.click()
  })
/** Whether the call's card still asks for an answer. */
const asks = () => button('approve') !== undefined

it.each([
  ['between turns', tell],
  ['in a turn', tellTurn],
] as const)(
  'keeps asking when the end of an earlier hold of the call is heard late, %s',
  async (when, say) => {
    if (when === 'in a turn')
      await act(async () => {
        void seen.submit?.({ text: 'Go on', attachments: [] })
        await new Promise((done) => setTimeout(done, 0))
      })
    await say(held(1_700))
    expect(asks()).toBe(true)
    // Answered, and held again for something else before its end was heard.
    await say(held(1_800))
    await say(ended({ pending_at: 1_700, resolved_at: 1_790 }))
    expect(asks()).toBe(true)
    // An older gate gives the time of the end alone.
    await say(ended({ resolved_at: 1_790 }))
    expect(asks()).toBe(true)
    // Both before the screen is drawn again.
    await say(held(1_900), ended({ pending_at: 1_800, resolved_at: 1_890 }))
    expect(asks()).toBe(true)

    await say(ended({ pending_at: 1_900, resolved_at: 1_950 }))
    expect(asks()).toBe(false)
  },
)

it('stops asking at the end an older gate tells', async () => {
  await tell(held(1_700))
  await tell(ended({ resolved_at: 1_790 }))
  expect(asks()).toBe(false)
})

it.each([
  ['approve', {}],
  [
    'allow once',
    {
      kind: 'filesystem_access',
      access_request: {
        attempted_path: '/data/a.txt',
        requested_root: '/data',
        error_code: 'S215',
      },
    },
  ],
] as const)(
  'takes an answer again when the call is held right after its "%s"',
  async (label, more) => {
    await tell(held(1_700, more as Partial<PendingApprovalRecord>))
    await press(label)
    await tell(
      held(1_800, more as Partial<PendingApprovalRecord>),
      ended({ pending_at: 1_700, resolved_at: 1_790 }),
    )
    await press(label)
    // Each answer is for the hold that was on the card.
    expect(resolve.mock.calls.map(([, , , opts]) => opts?.pendingAt)).toEqual([
      1_700, 1_800,
    ])
  },
)

it('says that an answer decided nothing after the card moved to the next hold', async () => {
  const folder = (requested_root: string) =>
    ({
      kind: 'filesystem_access',
      access_request: {
        attempted_path: `${requested_root}/a.txt`,
        requested_root,
        error_code: 'S215',
      },
    }) as const
  let refuse: (why: Error) => void = () => {}
  resolve.mockImplementationOnce(
    () =>
      new Promise((_done, fail) => {
        refuse = fail
      }),
  )
  await tell(held(1_700, folder('/data')))
  await press('allow once')
  await tell(held(1_800, folder('/etc')))
  await act(async () => refuse(new Error('Nothing was decided: it changed.')))
  expect(host.textContent).toContain('Nothing was decided: it changed.')
  expect(button('allow once')).toBeDefined()
})

it('saves the rule of "approve always" only when the answer counted', async () => {
  const always = async () => {
    await press('approve always (potentially destructive)')
    await press('Approve always')
  }
  const saved = () =>
    seen.calls.filter((id) => id === 'approval::approve-always').length
  await tell(held(1_700))
  resolve.mockRejectedValueOnce(new Error('Nothing was decided: it changed.'))
  await always()
  expect(host.textContent).toContain('Nothing was decided: it changed.')
  expect(saved()).toBe(0)

  await always()
  expect(saved()).toBe(1)
})

it('closes the question of "approve always" when the call is held for something else', async () => {
  await tell(held(1_700))
  await press('approve always (potentially destructive)')
  expect(button('Approve always')).toBeDefined()
  await tell(held(1_800))
  expect(button('Approve always')).toBeUndefined()
  expect(resolve).not.toHaveBeenCalled()
})
