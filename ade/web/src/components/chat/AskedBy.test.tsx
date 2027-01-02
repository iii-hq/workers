import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import type { Conversation, FunctionCallMessage } from '@/types/chat'

const CHILD: Conversation = {
  id: 'child',
  parentId: 'parent',
  title: 'child',
  subagentAppearance: { name: 'Look into the tests' },
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({ conversations: [CHILD] }),
}))

import { MessageList } from './MessageList'

const held: FunctionCallMessage = {
  id: 'held',
  role: 'function-call',
  functionId: 'shell::run',
  input: { command: 'ls' },
  pendingApproval: true,
  sessionId: 'child',
  functionCallId: 'fc-1',
  createdAt: 0,
}
const card = (chatId: string, extra: Partial<FunctionCallMessage> = {}) =>
  renderToStaticMarkup(
    <MessageList
      messages={[{ ...held, ...extra }]}
      sessionId={chatId}
      onResolveApproval={async () => {}}
      onResolveFilesystemAccess={async () => {}}
    />,
  )
const ASKS = /Look into the tests<\/span><\/button> asks/

// Prevents: approving a sub-agent's call for the chat's own agent's.
it("names the sub-agent on its call's card in the parent's chat", () => {
  expect(card('parent')).toMatch(ASKS)
  expect(
    card('parent', { filesystemAccess: { requestedRoot: '/work/other' } }),
  ).toMatch(ASKS)
  // The chat knows no name for it: still not the chat's own agent.
  expect(card('parent', { sessionId: 'unknown' })).toContain('Another chat')
})

// Prevents: a card that names the chat it stands in, and one that still asks
// once it was answered.
it('says nothing on the own calls of a chat, nor on an answered one', () => {
  expect(card('child')).not.toContain('asks')
  expect(card('parent', { pendingApproval: false })).not.toContain('asks')
})
