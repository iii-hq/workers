// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { subscribeObserved } from '@/lib/observe-events'
import {
  type ScreenReaderLevel,
  saveScreenReaderLevel,
} from '@/lib/screen-reader-level'
import type { Conversation, Message } from '@/types/chat'
import { TurnAnnouncer } from './TurnAnnouncer'

vi.mock('@/lib/observe-events', () => ({ subscribeObserved: vi.fn() }))
const subscribe = vi.mocked(subscribeObserved)

const ask: Message = { id: 'ask', role: 'user', content: 'Go', createdAt: 1 }
const text = (id: string, content: string): Message => ({
  id,
  role: 'assistant',
  content,
  createdAt: 1,
})
const call = (id: string, description: string): Message => ({
  id,
  role: 'function-call',
  functionId: 'shell::exec',
  description,
  input: {},
  running: true,
  createdAt: 1,
})

let root: Root
let host: HTMLDivElement
let clock = 0
const onFailure = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  localStorage.clear()
  onFailure.mockReset()
  subscribe.mockReset().mockResolvedValue(vi.fn())
  host = document.createElement('div')
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

async function look(
  messages: Message[],
  working: boolean,
  fields: Partial<Conversation> = {},
) {
  clock += 1
  const conversation: Conversation = {
    id: 'chat-1',
    title: 'Chat',
    model: null,
    messages,
    status: working ? 'working' : 'done',
    serverStatusUpdatedAt: clock,
    createdAt: 1,
    updatedAt: 1,
    ...fields,
  }
  await act(async () =>
    root.render(
      <TurnAnnouncer
        conversation={conversation}
        messages={messages}
        working={working}
        questions={[]}
        onFailure={onFailure}
      />,
    ),
  )
  return said()
}
const said = () => {
  const [detail, status] = host.querySelectorAll('[aria-live="polite"]')
  return { status: status.textContent, detail: detail.textContent }
}
const wait = (ms: number) => act(async () => vi.advanceTimersByTime(ms))

const first = text('first', 'I look at **both** first.')
const git = call('git', 'Read the history')
const rg = call('rg', 'Search the code')

it.each<[ScreenReaderLevel, string, string]>([
  ['status', '', ''],
  ['messages', 'Agent: I look at both first.', ''],
  ['everything', 'Agent: I look at both first.', 'Search the code'],
])('at %s says only what the level allows', async (level, message, step) => {
  saveScreenReaderLevel(level)
  await look([], false)
  expect((await look([ask], true)).status).toBe('Working')
  expect((await look([ask, first, git], true)).detail).toBe(message)
  // A newer step takes the place of the one still waiting for the message.
  expect((await look([ask, first, git, rg], true)).detail).toBe(message)
  await wait(2_000)
  expect(said().detail).toBe(step || message)
  const last = [ask, first, git, rg, text('last', 'All done.')]
  expect((await look(last, false)).status).toBe('Done')
  await wait(20_000)
  expect(said()).toEqual({ status: '', detail: '' })
})

it('replays nothing when a chat opens, switches, loads or raises its level', async () => {
  saveScreenReaderLevel('everything')
  const turn = [ask, first, git]
  const nothing = { status: '', detail: '' }
  expect(await look([], false, { hydrated: false })).toEqual(nothing)
  expect(await look(turn, true, { hydrated: true })).toEqual(nothing)
  expect(await look(turn, false, { id: 'chat-2' })).toEqual(nothing)
  await act(async () => saveScreenReaderLevel('status'))
  await look(turn, true, { id: 'chat-3' })
  await act(async () => saveScreenReaderLevel('everything'))
  await wait(3_000)
  expect(said()).toEqual(nothing)
})

it('keeps following a chat whose transcript is read again', async () => {
  saveScreenReaderLevel('messages')
  await look([], false)
  // The first send creates the session, which marks the draft unread.
  const unread = await look([ask], true, { hydrated: false })
  expect(unread.status).toBe('Working')
  const again = await look([ask, first, git], true, { hydrated: true })
  expect(again.detail).toBe('Agent: I look at both first.')
})

it('says a message and the status that lands with it in one go', async () => {
  saveScreenReaderLevel('messages')
  await look([], false)
  await look([ask], true)
  const now = await look([ask, first, git], false, { statusReason: 'stopped' })
  expect(now).toEqual({
    status: 'Working',
    detail: 'Agent: I look at both first. Stopped',
  })
})

it('gives a failure to the region that interrupts, and nothing else', async () => {
  await look([], false)
  await look([ask], true)
  await look([ask], false, { status: 'error', statusReason: 'no credit' })
  expect(onFailure.mock.calls).toEqual([['response failed: no credit']])
  expect(said().status).toBe('Working')
})

it('says how a turn ended whose transcript never came', async () => {
  await look([], true, { hydrated: false })
  expect(await look([], false, { hydrated: false })).toEqual({
    status: 'Done',
    detail: '',
  })
})

it('reads no history out when the transcript comes late', async () => {
  saveScreenReaderLevel('everything')
  await look([], true, { hydrated: false })
  await look([], true, { hydrated: false })
  await look([ask, first, git], true)
  await wait(20_000)
  expect(said()).toEqual({ status: '', detail: '' })
})

it('does not say "Done" over the failure a completed turn left', async () => {
  await look([ask], true)
  const failure: Message = {
    id: 'failure',
    role: 'system',
    kind: 'turn-failure',
    content: 'The reply is not in the asked form.',
    createdAt: 1,
  }
  expect(await look([ask, failure], false)).toEqual({ status: '', detail: '' })
  // A retry adds no message of the person's, and its success is news.
  await look([ask, failure], true)
  const reply = text('reply', 'All done.')
  expect((await look([ask, failure, reply], false)).status).toBe('Done')
})

const started = {
  session_id: 'chat-1',
  compaction_id: 'cmp_1',
  phase: 'started',
  trigger: 'command',
}
const completed = { ...started, phase: 'completed', status: 'ok' }
const stopped = { statusReason: 'stopped' }
const command: Message = { ...ask, id: 'cmd', command: true }
const receive = (event: unknown) => subscribe.mock.calls[0][2](event)

it.each(['before', 'after'])('old error %s completion', async (order) => {
  const error = { status: 'error', statusReason: 'old reason' } as const
  await look([ask], false, error)
  receive(started)
  const busy = await look([ask], true, { statusReason: 'other words' })
  expect(busy.status).toBe('Compacting the conversation')
  await wait(20_000)
  if (order === 'before') await look([ask], false, error)
  receive(completed)
  if (order === 'after') await look([ask], false, error)
  expect(said().status).toBe('Compacted the conversation')
  expect(onFailure).not.toHaveBeenCalled()
})

it('keeps a second, busy command apart from the one that is running', async () => {
  await look([ask], false, stopped)
  receive(started)
  receive({ ...completed, compaction_id: 'cmp_2', status: 'busy' })
  await look([ask], true)
  receive(completed)
  const end = await look([ask], false, stopped)
  expect(end.status).toBe('Compacted the conversation')
})

it('recognizes a start delivered after the working status', async () => {
  await look([ask], false, stopped)
  await look([ask], true)
  receive(started)
  const end = await look([ask], false, stopped)
  expect(end.status).toBe('Compacting the conversation')
  receive(completed)
  expect(said().status).toBe('Compacted the conversation')
})

it('opens mid-command and stays silent on restoration without events', async () => {
  const notice: Message = {
    id: 'notice',
    role: 'system',
    kind: 'notice',
    compaction: { trigger: 'command' },
    content: 'other words',
    createdAt: 2,
  }
  await look([ask, notice], true)
  expect((await look([ask], false, stopped)).status).toBe('')
  receive(completed)
  expect(said().status).toBe('Compacted the conversation')
  await wait(20_000)
  await look([ask, command], true)
  expect((await look([ask], false, stopped)).status).toBe('')
})

it('hears a turn starting before the old completion reaches the page', async () => {
  await look([ask], false, stopped)
  receive(started)
  await look([ask, command], true)
  const next = [ask, command, { ...ask, id: 'next' }]
  await look(next, true)
  receive(completed)
  expect((await look(next, false)).status).toBe('Done')
})

it('opens mid-command with only the completion event', async () => {
  await look([ask], true)
  receive(completed)
  const end = await look([ask], false, stopped)
  expect(end.status).toBe('Compacted the conversation')
})

it.each(['inline', 'limit', 'auto'])('turn and %s', async (trigger) => {
  await look([ask], false)
  await look([ask], true)
  if (trigger === 'auto') receive({ ...started, trigger })
  receive({ ...completed, trigger })
  if (trigger !== 'auto') expect(said().status).toBe('Working')
  expect((await look([ask], false, stopped)).status).toBe('Stopped')
})

it('drops late events when the person switches chats', async () => {
  const off = vi.fn()
  let ready!: (dispose: () => void) => void
  subscribe.mockReturnValueOnce(
    new Promise((resolve) => {
      ready = resolve
    }),
  )
  await look([ask], false)
  await look([ask], false, { id: 'chat-2' })
  receive(completed)
  expect(said().status).toBe('')
  await act(async () => ready(off))
  expect(off).toHaveBeenCalledOnce()
})
