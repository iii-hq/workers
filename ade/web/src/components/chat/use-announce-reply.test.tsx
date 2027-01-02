// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import { useAnnounceReply } from './use-announce-reply'

const reply = (content: string, more = {}): Message => ({
  id: 'r',
  role: 'assistant',
  content,
  stopReason: 'end',
  createdAt: 0,
  ...more,
})
const call = (): Message => ({
  id: 'c',
  role: 'function-call',
  functionId: 'shell::exec',
  input: {},
  createdAt: 0,
})

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: ReturnType<typeof createRoot> | undefined
beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  act(() => root?.unmount())
  vi.useRealTimers()
})

const user = (id: string): Message => ({
  id,
  role: 'user',
  content: 'Hi',
  createdAt: 0,
})
const notice = (more = {}): Message => ({
  id: 's',
  role: 'system',
  content: 'A notice.',
  createdAt: 0,
  ...more,
})
const OLD = [user('q1'), reply('Old', { id: 'old' })]
const ASKED = [...OLD, user('q2')]

/** A chat, and what it has said by the time it is quiet. */
const open = () => {
  const announce = vi.fn()
  function Chat(props: Parameters<typeof useAnnounceReply>[0]) {
    useAnnounceReply(props)
    return null
  }
  root = createRoot(document.createElement('div'))
  const at = (
    working: boolean,
    messages: Message[],
    { chat = 'a', failed = false, loaded = true } = {},
  ) =>
    act(() =>
      root?.render(
        <Chat {...{ chat, loaded, working, failed, messages, announce }} />,
      ),
    )
  const said = () => {
    act(() => vi.runAllTimers())
    return announce.mock.calls.map(([text]) => text)
  }
  return { at, said }
}

it('says a finished answer once, and nothing while it is written', () => {
  const { at, said } = open()
  at(false, OLD)
  at(true, ASKED)
  at(true, [...ASKED, reply('One', { streaming: true })])
  at(true, [...ASKED, reply('One two', { streaming: true })])
  expect(said()).toEqual([])
  // The end overtakes the last words, and takes the streaming flag along.
  at(false, [...ASKED, reply('One two')])
  at(false, [...ASKED, reply('One two three.', { agent: 'Codex' })])
  expect(said()).toEqual(['Codex: One two three.'])
  at(false, [...ASKED, reply('One two three.', { agent: 'Codex' })])
  expect(said()).toHaveLength(1)
})

it('finds the answer before a queued message or a marker', () => {
  const { at, said } = open()
  at(false, OLD)
  at(true, ASKED)
  const first = [...ASKED, reply('First.', { id: 'r1' })]
  at(false, [...first, notice({ kind: 'compaction' }), user('q3')])
  // The next turn starts before the wait is over.
  at(true, [...first, notice({ kind: 'compaction' }), user('q3')])
  expect(said()).toEqual(['Agent: First.'])
  at(false, [...first, user('q3'), reply('Second.', { id: 'r2' })])
  expect(said()).toEqual(['Agent: First.', 'Agent: Second.'])
})

it('says an answer when the next turn follows without a rest', () => {
  for (const seenBefore of [true, false]) {
    const { at, said } = open()
    if (seenBefore) at(false, OLD)
    at(true, ASKED)
    // Written into the running turn: what stands before it isn't the answer.
    const step = reply('A step.', { id: 'r0', stopReason: 'function_call' })
    at(true, [...ASKED, step, user('q2b')])
    expect(said()).toEqual([])
    // As the store has it: written to its end, and still marked as streaming.
    const answer = reply('First.', { id: 'r1', streaming: true })
    const first = [...ASKED, step, user('q2b'), answer]
    at(true, first)
    at(true, [...first, user('q3')])
    expect(said()).toEqual([])
    at(true, [
      ...first,
      user('q3'),
      reply('Sec', { id: 'r2', streaming: true }),
    ])
    expect(said()).toEqual(['Agent: First.'])
    at(false, [...first, user('q3'), reply('Second.', { id: 'r2' })])
    expect(said()).toEqual(['Agent: First.', 'Agent: Second.'])
    act(() => root?.unmount())
  }
})

it('says the answer of a turn that ran when the chat was opened', () => {
  const { at, said } = open()
  at(true, [...ASKED, reply('Half', { streaming: true })])
  at(false, [...ASKED, reply('Whole.')])
  expect(said()).toEqual(['Agent: Whole.'])
})

it('keeps quiet about what loads after the chat was opened', () => {
  const { at, said } = open()
  const now = reply('New.', { id: 'new', streaming: true })
  at(true, [], { loaded: false })
  at(true, [user('q2')])
  // An older page lands in front, with the last turn's answer.
  at(true, [...ASKED, now])
  expect(said()).toEqual([])
  at(false, [...ASKED, now])
  expect(said()).toEqual(['Agent: New.'])
  act(() => root?.unmount())

  const again = open()
  again.at(true, [], { loaded: false })
  again.at(true, ASKED)
  again.at(true, [...ASKED, now])
  expect(again.said()).toEqual([])
})

it('knows the old answer when the question gets its stored id', () => {
  const { at, said } = open()
  at(false, OLD)
  at(true, [...OLD, user('sent')])
  at(true, [...OLD, user('stored'), reply('New', { streaming: true })])
  expect(said()).toEqual([])
})

it('waits for the whole answer when a command comes in between', () => {
  const { at, said } = open()
  at(false, OLD)
  at(true, ASKED)
  const command = { ...user('c1'), command: true } as Message
  const half = [...ASKED, reply('Half', { streaming: true }), command]
  at(true, [...half, notice()])
  at(true, [...half, notice(), reply('More', { id: 'r2' })])
  expect(said()).toEqual([])
  at(false, [...ASKED, reply('Half and the rest.'), command, notice()])
  expect(said()).toEqual(['Agent: Half and the rest.'])
})

it('says no old answer when a compaction runs as the chat is opened', () => {
  const { at, said } = open()
  const compact = [
    ...OLD,
    { ...user('c1'), command: true } as Message,
    notice(),
  ]
  at(true, compact)
  at(false, compact)
  expect(said()).toEqual([])
})

it('says the first answer of a new chat, however late it is loaded', () => {
  const { at, said } = open()
  at(false, [])
  at(true, [user('q')], { loaded: false })
  at(true, [user('q'), reply('Half', { streaming: true })])
  at(false, [user('q'), reply('Whole.')])
  expect(said()).toEqual(['Agent: Whole.'])
})

it('says that there is a picture', () => {
  const { at, said } = open()
  at(false, OLD)
  at(true, ASKED)
  at(false, [...ASKED, reply('', { pictures: [{ id: 'p' }] })])
  expect(said()).toEqual(['Agent: Picture.'])
})

it.each([
  ['a turn without an answer', [ASKED, ASKED]],
  ['one nobody asked for, without an answer', [OLD, OLD]],
  ['one that ends with a call', [ASKED, [...ASKED, reply('Half'), call()]]],
  [
    'a failure notice',
    [ASKED, [...ASKED, reply('Half'), notice({ kind: 'turn-failure' })]],
  ],
  [
    'a cut answer',
    [ASKED, [...ASKED, reply('Half', { stopReason: 'aborted' })]],
  ],
  [
    'a failed answer',
    [ASKED, [...ASKED, reply('Half', { stopReason: 'error' })]],
  ],
])('says nothing after %s', (_, [during, after]) => {
  for (const seenBefore of [true, false]) {
    const { at, said } = open()
    if (seenBefore) at(false, OLD)
    at(true, during)
    at(false, after)
    // Opened during a turn nobody asked for, an old answer can't be told.
    if (seenBefore || during !== OLD) expect(said()).toEqual([])
    act(() => root?.unmount())
  }
})

it('says nothing after a stop, a failed turn or a look at another chat', () => {
  const { at, said } = open()
  const half = [...ASKED, reply('Half')]
  at(false, OLD)
  at(true, half)
  at(true, half, { failed: true })
  at(false, half, { failed: true })
  at(false, half)
  expect(said()).toEqual([])
  at(true, half)
  at(false, half, { failed: true })
  expect(said()).toEqual([])
  at(true, half)
  at(false, half, { chat: 'b' })
  expect(said()).toEqual([])
})
