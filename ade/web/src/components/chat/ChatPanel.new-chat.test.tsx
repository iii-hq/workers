// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { NewChatFacts } from '@/hooks/use-new-chat-rows'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  store: {} as Record<string, unknown>,
  /** What each panel gave its chat, by the chat. */
  facts: new Map<string, unknown>(),
  narrow: false,
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.store,
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, mocks.narrow],
}))
vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: () => false,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: () => null,
}))
vi.mock('./ChatView', () => ({
  ChatView: (props: { conversation: Conversation; newChatFacts?: unknown }) => {
    mocks.facts.set(props.conversation.id, props.newChatFacts)
    return null
  },
}))

import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  chatPaneKey,
  resetChatPanesForTest,
  savePaneChat,
} from '@/lib/chat-pane-selection'
import { ChatPanel } from './ChatPanel'

const chat = (id: string, more: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  started: true,
  createdAt: 1,
  updatedAt: 1,
  ...more,
})
const fresh = chat('new', { draft: true, started: false })

function store(conversations: Conversation[], more: object = {}) {
  mocks.store = {
    conversations,
    activeId: 'new',
    active: conversations.find((c) => c.id === 'new') ?? null,
    watchConversation: () => () => {},
    createNew: vi.fn(),
    select: vi.fn(),
    backend: {},
    modelOptions: [],
    catalogLoading: false,
    conversationsLoading: false,
    connectionState: 'connected',
    missingConversationIds: new Set(),
    ...more,
  }
}

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  sessionStorage.clear()
  resetChatPanesForTest()
  mocks.facts.clear()
  root = createRoot(document.createElement('div'))
})
afterEach(() => act(async () => root.unmount()))

const draw = (...panels: React.ReactElement[]) =>
  act(async () => root.render(<TooltipProvider>{panels}</TooltipProvider>))
const facts = () => mocks.facts.get('new') as NewChatFacts | null | undefined

it('knows somebody new from somebody who has used iii', async () => {
  // A new element each time: React skips one it has drawn already.
  const panel = () => <ChatPanel key="a" />
  store([fresh])
  await draw(panel())
  // The first steps.
  expect(facts()).toBeUndefined()
  // Two hundred newer runs of automations fill the page of the list.
  store([fresh], { olderConversations: { hasMore: true } })
  await draw(panel())
  expect(facts()).toMatchObject({ needs: [] })
  store([fresh, chat('old')])
  await draw(panel())
  expect(facts()?.conversations).toHaveLength(2)
})

it('says nothing until the list was read, and keeps the rows on a reconnect', async () => {
  const panel = () => <ChatPanel key="a" />
  const chats = [fresh, chat('old')]
  store([fresh], { conversationsLoading: true })
  await draw(panel())
  expect(facts()).toBeNull()
  store(chats)
  await draw(panel())
  expect(facts()).toBeTruthy()
  store(chats, { conversationsLoading: true })
  await draw(panel())
  expect(facts()).toBeTruthy()
})

it('has no rows in a column that is one chat, nor in a chat that has begun', async () => {
  store([fresh, chat('old')])
  await draw(<ChatPanel key="a" conversationId="new" />)
  expect(facts()).toBeNull()
  mocks.facts.clear()
  store([chat('new'), chat('old')])
  await draw(<ChatPanel key="b" />)
  expect(facts()).toBeNull()
})

it('counts a chat beside it as in sight, not one behind another tab', async () => {
  store([fresh, chat('beside')])
  savePaneChat(chatPaneKey('t', 'left'), 'new')
  savePaneChat(chatPaneKey('t', 'right'), 'beside')
  const both = (visible: boolean) => [
    <ChatPanel key="l" paneKey={chatPaneKey('t', 'left')} />,
    <ChatPanel key="r" paneKey={chatPaneKey('t', 'right')} visible={visible} />,
  ]
  await draw(...both(true))
  expect([...(facts()?.inSight ?? [])].sort()).toEqual(['beside', 'new'])
  await draw(...both(false))
  expect([...(facts()?.inSight ?? [])]).toEqual(['new'])
})
