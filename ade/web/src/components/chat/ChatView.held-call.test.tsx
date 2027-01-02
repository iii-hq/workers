// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { HeldCall } from '@/lib/backend/types'
import type { Conversation, FunctionCallMessage } from '@/types/chat'
import type { MessageList } from './MessageList'

type MessageListProps = ComponentProps<typeof MessageList>

const list = vi.hoisted(() => ({ props: null as unknown }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: (props: unknown) => {
    list.props = props
    return <div />
  },
}))

import { ChatView } from './ChatView'
import { withHeldCalls } from './use-held-calls'

const call: FunctionCallMessage = {
  id: 'm1',
  role: 'function-call',
  functionId: 'shell::exec',
  functionCallId: 'fc_1',
  input: { command: 'npm' },
  running: true,
  createdAt: 1,
}
const conversation: Conversation = {
  id: 's1',
  title: 'Release 1.2',
  model: 'anthropic::claude',
  status: 'working',
  hydrated: true,
  started: true,
  messages: [call],
  createdAt: 1,
  updatedAt: 2,
}
const held: HeldCall = {
  sessionId: 's1',
  questionId: 'lm_1',
  header: 'Permission',
  functionId: 'email::send',
  what: 'Call email::send on laptop',
  input: '{"to":"petra@praxis.example"}',
  truncated: false,
  allow: 'Allow once',
  deny: 'Deny',
}

let root: Root
let host: HTMLDivElement
let open: ReadonlyMap<string, HeldCall>
let ring: () => void
const backend = {
  id: 'real',
  stream: vi.fn(async function* () {}),
  resolveApproval: vi.fn(async () => {}),
  heldCalls: vi.fn(async () => open),
  answerHeldCall: vi.fn(async () => {}),
  onAskChanged: (_: string, onEvent: () => void) => {
    ring = onEvent
    return () => {}
  },
}
const shown = () => props().messages[0]
const props = () => list.props as MessageListProps
const settled = (run: () => unknown) =>
  act(async () => {
    await run()
  })

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  open = new Map([['fc_1', held]])
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={backend as unknown as ChatBackend}
          modelOptions={[{ id: 'anthropic::claude', label: 'Claude' }]}
          catalogLoading={false}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

it('a waiting call shows what the card asks about, not what the transcript says', () => {
  expect(shown()).toMatchObject({
    pendingApproval: true,
    running: false,
    functionId: 'email::send',
    input: '{"to":"petra@praxis.example"}',
    heldCall: held,
  })
})

it('its card takes the answer, with one of the card’s own choices', async () => {
  await settled(() => props().onAnswerHeldCall?.(held, 'allow'))
  expect(backend.answerHeldCall).toHaveBeenCalledWith(held, 'Allow once')
  await settled(() => props().onAnswerHeldCall?.(held, 'deny'))
  expect(backend.answerHeldCall).toHaveBeenLastCalledWith(held, 'Deny')
})

/** Prevents: a lasting permission at the gate for a call whose card has none. */
it('while a card holds a call, no answer reaches the approval gate', async () => {
  const { onAnswerHeldCall, onResolveApproval, onAlwaysAllow } = props()
  await expect(onAnswerHeldCall?.(held, 'always')).rejects.toThrow('always')
  const cut = { ...held, truncated: true }
  await expect(onAnswerHeldCall?.(cut, 'allow')).rejects.toThrow('allow')
  for (const answer of [
    onResolveApproval?.('s1', 'fc_1', 'allow'),
    onResolveApproval?.('s1', 'fc_1', 'deny'),
    onAlwaysAllow?.('s1', 'fc_1', 'shell::exec'),
  ]) {
    await expect(answer).rejects.toThrow('its own card')
  }
  expect(backend.answerHeldCall).not.toHaveBeenCalled()
  expect(backend.resolveApproval).not.toHaveBeenCalled()
})

it('once the card is settled, in any client, the call runs on', async () => {
  open = new Map()
  await act(async () => ring())
  expect(shown()).toBe(call)
  // What the approval gate holds goes there, as before.
  await settled(() => props().onResolveApproval?.('s1', 'fc_1', 'allow'))
  expect(backend.resolveApproval).toHaveBeenCalledOnce()
})

describe('a read that fails', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    open = new Map()
    backend.heldCalls.mockRejectedValueOnce(new Error('the harness is away'))
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('is tried again, and until then the card stays', async () => {
    await act(async () => ring())
    expect(shown()).toMatchObject({ heldCall: held })
    await act(async () => vi.advanceTimersByTimeAsync(1_000))
    expect(shown()).toBe(call)
  })

  it('is not tried again once the chat is closed', async () => {
    await act(async () => ring())
    const reads = backend.heldCalls.mock.calls.length
    await act(async () => root.render(null))
    await act(async () => vi.advanceTimersByTimeAsync(60_000))
    expect(backend.heldCalls).toHaveBeenCalledTimes(reads)
  })
})

it('a card is shown once, also when the page holds two rows for its call', () => {
  const other: FunctionCallMessage = {
    ...call,
    id: 'm2',
    functionCallId: 'fc_2',
  }
  const standIn: FunctionCallMessage = { ...call, id: 'm3' }
  const rows = withHeldCalls([call, other, standIn], open)
  expect(rows.map((row) => row.id)).toEqual(['m1', 'm2'])
  expect(rows[0]).toMatchObject({ heldCall: held })
  expect(rows[1]).toBe(other)
})
