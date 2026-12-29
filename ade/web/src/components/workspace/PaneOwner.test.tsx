import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, expect, it, vi } from 'vitest'
import { publishSessionParents } from '@/lib/session-parents'
import type { WorkspaceTab } from '@/lib/workspace-tabs'
import { PaneOwner } from './PaneOwner'

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({
    conversations: [
      { id: 'a', title: 'Fix the login' },
      { id: 'b', title: 'Write the docs' },
    ],
    conversationRecords: [
      { id: 'a', title: 'Fix the login' },
      { id: 'b', title: 'Write the docs' },
      { id: 'part', title: 'Look at the logs' },
      { id: 'side', title: 'Side chat · Fix the login' },
      { id: 'nameless', title: 'nameless' },
    ],
  }),
}))

const tab = (chats: string[], owner?: string): WorkspaceTab => ({
  id: 'tab',
  name: 'tab',
  columns: chats.length + 1,
  screens: [...chats.map((id) => `chat:${id}` as const), 'ext:browser'],
  paneIds: [...chats.map((_, index) => `chat-${index}`), 'browser'],
  ...(owner ? { paneChats: { browser: owner } } : {}),
})
const shown = (chats: string[], owner?: string, paneId = 'browser') =>
  renderToStaticMarkup(
    <PaneOwner tab={tab(chats, owner)} paneId={paneId} />,
  ).replace(/<[^>]+>/g, '')

afterEach(() => publishSessionParents([]))

it('names the chat a panel belongs to, with two chats side by side', () => {
  expect(shown(['a', 'b'], 'a')).toBe('Panel of Fix the login')
  expect(shown(['a', 'b'], 'b')).toBe('Panel of Write the docs')
})

it('says nothing where there is nothing to tell apart', () => {
  expect(shown(['a'], 'a')).toBe('')
  // The same chat twice is one chat.
  expect(shown(['a', 'a'], 'a')).toBe('')
  // Every chat's page, and the chats themselves.
  expect(shown(['a', 'b'])).toBe('')
  expect(shown(['a', 'b'], 'a', 'chat-0')).toBe('')
})

it('names a sub-agent after the chat it is part of', () => {
  publishSessionParents(
    ['part', 'side', 'nameless'].map((id) => ({ id, parent: 'a', since: 1 })),
  )
  expect(shown(['a', 'b'], 'part')).toBe(
    'Panel of Fix the login › Look at the logs',
  )
  // Not its chat's name twice, and never an id.
  expect(shown(['a', 'b'], 'side')).toBe('Panel of Fix the login › Side chat')
  expect(shown(['a', 'b'], 'nameless')).toBe('Panel of Fix the login')
})
