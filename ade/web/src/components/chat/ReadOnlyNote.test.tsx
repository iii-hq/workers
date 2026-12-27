// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { setMentionSessionOpener } from '@/lib/mentions/open-session'
import type { MentionViewState } from '@/lib/mentions/views'
import type { Conversation } from '@/types/chat'

const read = vi.hoisted(() => ({
  state: { status: 'loading' } as MentionViewState,
}))
vi.mock('@/lib/mentions/views', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useMentionView: () => read.state,
}))

import { ReadOnlyNote } from './ReadOnlyNote'

const READ_ONLY = 'This conversation is read-only.'

function chat(id: string, extra: Partial<Conversation> = {}): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    ...extra,
  }
}
const subagent = (id: string, parentId: string) =>
  chat(id, {
    title: `Agent ${id}`,
    parentId,
    sessionMetadata: { read_only: true, parent_session_id: parentId },
  })

let host: HTMLElement
let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  read.state = { status: 'loading' }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})
const show = (conversation: Conversation, chats: Conversation[]) =>
  act(async () =>
    root.render(<ReadOnlyNote conversation={conversation} chats={chats} />),
  )

// Prevents: a sub-agent's chat that is a dead end, or that names its parent
// as it was called before a rename.
it('names the chat to write to as it is called now, and opens it', async () => {
  const opened = vi.fn()
  const off = setMentionSessionOpener(opened)
  const child = subagent('child', 'parent')
  await show(child, [chat('parent', { title: 'Fix login' }), child])
  expect(host.textContent).toBe(
    "This is a sub-agent's chat. Write to Fix login.",
  )
  await show(child, [chat('parent', { title: 'Fix sign-in' }), child])
  expect(host.textContent).toContain('Write to Fix sign-in.')
  await act(async () => host.querySelector('button')?.click())
  expect(opened).toHaveBeenCalledWith('parent')
  off()
})

// Prevents: a long name that pushes the sentence apart, or that can't be read
// in full anywhere.
it('cuts a long name and keeps the whole one on the link', async () => {
  const title = 'Fix the login form that forgets the address every time'
  const child = subagent('child', 'parent')
  await show(child, [child, chat('parent', { title })])
  expect(host.textContent).toMatch(/Write to Fix the login form .*…\.$/)
  expect(host.querySelector('button')?.title).toBe(title)
})

// Prevents: sending the person on to a chat they can't write to either.
it("passes over a parent that is a sub-agent's chat itself", async () => {
  const outer = subagent('outer', 'top')
  const inner = subagent('inner', 'outer')
  await show(inner, [inner, outer, chat('top', { title: 'Fix login' })])
  expect(host.textContent).toContain('Write to Fix login.')
})

// Prevents: a session id shown as a name, and a link to a chat that is gone.
it('names a parent that is not loaded once it was read, never by its id', async () => {
  const child = subagent('child', 'parent')
  await show(child, [child])
  expect(host.textContent).toBe(READ_ONLY)
  read.state = { status: 'ready', view: { id: 'parent', label: 'Fix login' } }
  await show(child, [child])
  expect(host.textContent).toContain('Write to Fix login.')
  read.state = { status: 'missing' }
  await show(child, [child])
  expect(host.textContent).toBe(READ_ONLY)
  await show(child, [child, chat('parent')])
  expect(host.textContent).toBe(READ_ONLY)
})

// Prevents: calling every read-only chat a sub-agent's, and a hang on two
// chats that name each other as parent.
it('keeps the plain sentence where there is no chat to write to', async () => {
  await show(chat('alone', { sessionMetadata: { read_only: true } }), [])
  expect(host.textContent).toBe(READ_ONLY)
  const a = subagent('a', 'b')
  await show(a, [a, subagent('b', 'a')])
  expect(host.textContent).toBe(READ_ONLY)
})
