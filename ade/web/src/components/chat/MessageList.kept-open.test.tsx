// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { MessageList } from './MessageList'

const call = (
  id: string,
  more: Partial<FunctionCallMessage> = {},
): Message => ({
  id: `e_${id}:1`,
  role: 'function-call',
  functionCallId: id,
  functionId: `shell::${id}`,
  input: { command: `run ${id}` },
  output: `result of ${id}`,
  createdAt: 0,
  durationMs: 10,
  ...more,
})
const thought = (id: string, streaming = false): Message => ({
  id,
  role: 'thought',
  content: `reasoning ${id}`,
  durationMs: streaming ? 0 : 100,
  streaming,
  createdAt: 0,
})

let host: HTMLDivElement
let root: Root
const load = vi.fn()
let chat = 0
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  load.mockReset()
  chat++
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

/** One chat on screen, as ChatPanel does it: another chat is another list. */
const open = (messages: Message[], name = 'a') =>
  act(() =>
    root.render(
      <MessageList
        key={name}
        sessionId={`${name}-${chat}`}
        messages={messages}
        onLoadActivityEntries={load}
      />,
    ),
  )
const away = () => open([call('other')], 'b')
const click = (selector: string) =>
  act(() => host.querySelector<HTMLElement>(selector)?.click())
const row = (id: string) => `[data-function-id="shell::${id}"]`
const isOpen = (id: string) =>
  host.querySelector<HTMLElement>(row(id))?.dataset.expanded
const thoughtIsOpen = () =>
  host.querySelector('.chat-thought__summary')?.getAttribute('aria-expanded')
const batch = () =>
  host.querySelector<HTMLElement>('[data-function-call-group]')?.dataset
    .expanded

it('keeps a call open while another chat is looked at', async () => {
  await open([call('one')])
  expect(isOpen('one')).toBe('false')
  await click(`${row('one')} [data-message-action="toggle"]`)
  await away()
  expect(isOpen('other')).toBe('false')
  // Read again, a thought before it is gone and its block's number is another.
  await open([call('one', { id: 'e_one:0' })])
  expect(isOpen('one')).toBe('true')
  await click(`${row('one')} [data-message-action="toggle"]`)
  await away()
  await open([call('one')])
  expect(isOpen('one')).toBe('false')
})

it('keeps a thought open', async () => {
  await open([thought('t1')])
  await click('.chat-thought__summary')
  await away()
  await open([thought('t1')])
  expect(thoughtIsOpen()).toBe('true')
})

it('leaves a thought that ends as the reader put it, and folds it untouched', async () => {
  await open([thought('t1', true)])
  expect(thoughtIsOpen()).toBe('true')
  await open([thought('t1')])
  expect(thoughtIsOpen()).toBe('false')
  await click('.chat-thought__summary')
  await open([thought('t1', true)])
  await open([thought('t1')])
  expect(thoughtIsOpen()).toBe('true')
})

it('keeps a batch open, also with older calls before it, and reads what it shows', async () => {
  const calls = ['two', 'three', 'four'].map((id) => call(id))
  await open(calls)
  expect(batch()).toBe('false')
  await click('[data-function-call-group] button[aria-expanded="false"]')
  expect(batch()).toBe('true')
  await away()
  const unread = call('one', { unloaded: true, output: undefined })
  await open([unread, ...calls])
  expect(batch()).toBe('true')
  expect(load).toHaveBeenCalledWith(['e_one'])
})

it('keeps a row of observers open, also with an older one before it', async () => {
  const observe = (id: string) =>
    call(id, { functionId: 'harness::observe', input: { function_id: id } })
  const run = () =>
    host.querySelector<HTMLElement>('[data-message-role="observe-run"]')
  await open([observe('b'), observe('c')])
  expect(run()?.dataset.expanded).toBe('false')
  await click('[data-message-action="toggle-observe-run"]')
  await away()
  await open([observe('a'), observe('b'), observe('c')])
  expect(run()?.dataset.expanded).toBe('true')
})
