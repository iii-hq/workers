// @vitest-environment jsdom
import { act } from 'react'
import { expect, it, vi } from 'vitest'

/** What belongs to a message stays out of the box while it holds an answer. */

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
vi.mock('../ChatAside', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ChatAside: () => null,
}))
vi.mock('../MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import {
  appended,
  arrives,
  ask,
  enter,
  field,
  rings,
  sent,
  settle,
  settled,
  setUpTestChat,
  show,
  state,
  type,
} from './chat-for-tests'

setUpTestChat(mocks)

const answered = (other: string) => [[{ header: 'Tree', other }]]

it('takes a command for the words of the answer', async () => {
  await show()
  await arrives(ask())
  await type('/clear the table')
  await enter()
  expect(sent()).toEqual(answered('/clear the table'))
})

it('keeps a long text that is pasted, where an answer takes no files', async () => {
  // What the old editor asks of a paste and jsdom doesn't have.
  vi.stubGlobal('ClipboardEvent', Event)
  vi.stubGlobal('DragEvent', class extends Event {})
  await show()
  await arrives(ask({ takesFiles: false }))
  const long = 'a long line of words\n'.repeat(2000)
  await act(async () => {
    const event = new Event('paste', { bubbles: true, cancelable: true })
    Object.defineProperty(event, 'clipboardData', {
      value: {
        files: [],
        items: [],
        types: ['text/plain'],
        getData: (type: string) => (type === 'text/plain' ? long : ''),
      },
    })
    field().dispatchEvent(event)
  })
  await settled()
  // As a file it would have gone to the message, with a word about it.
  expect(state.files).toEqual([])
  expect(appended).not.toHaveBeenCalled()
})

it('gives the message back with its file', async () => {
  state.draft = 'before and after'
  state.files = [
    { id: 'f1', name: 'plan.txt', type: 'text/plain', size: 1 },
  ] as typeof state.files
  await show()
  expect(field().textContent).toContain('plan.txt')
  await arrives(ask())
  expect(field().textContent).not.toContain('plan.txt')
  await type('a fig')
  settle('q1', { outcome: 'withdrawn' })
  state.draft = 'before and after'
  await rings()
  await settled()
  expect(field().textContent).toContain('plan.txt')
  expect(field().textContent).toContain('before and after')
})
