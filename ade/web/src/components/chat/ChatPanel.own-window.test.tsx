// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { resetChatPanesForTest } from '@/lib/chat-pane-selection'
import { setChatWindowSessionForTests } from '@/lib/chat-window-identity'
import type { Conversation } from '@/types/chat'

/** The chat pane of a chat's own window. */

const mocks = vi.hoisted(() => ({ store: {} }))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.store,
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, false],
}))
vi.mock('@/hooks/use-media-query', async (original) => ({
  ...(await original<object>()),
  useMediaQuery: () => false,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: () => null,
}))
vi.mock('./ChatView', () => ({
  ChatView: ({ onStartNewChat }: { onStartNewChat: (d: object) => void }) => {
    return (
      <textarea
        aria-label="composer"
        onClick={() =>
          onStartNewChat({ text: 'Go on from here', attachments: [] })
        }
      />
    )
  },
}))

import { ChatPanel } from './ChatPanel'

const chat: Conversation = {
  id: 's_1',
  title: 'Fix the login page',
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
}
let root: Root
let host: HTMLElement
const mount = () =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ChatPanel conversationId="s_1" />
      </TooltipProvider>,
    ),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  sessionStorage.clear()
  resetChatPanesForTest()
  mocks.store = {
    conversations: [chat],
    activeId: 's_1',
    active: chat,
    watchConversation: () => () => {},
    select: vi.fn(),
    backend: {},
    modelOptions: [],
    connectionState: 'connected',
    missingConversationIds: new Set(),
  }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatWindowSessionForTests(null)
  vi.unstubAllGlobals()
})

it("a new chat that goes on from a chat's own window opens beside it", async () => {
  setChatWindowSessionForTests('s_1')
  const beside = vi.fn()
  Object.assign(mocks.store, {
    createNew: () => 'new',
    openConversationInPanel: beside,
    setSystemPrompt: vi.fn(),
    setThinkingLevel: vi.fn(),
  })
  await mount()
  await act(async () => host.querySelector('textarea')?.click())
  expect(beside).toHaveBeenCalledWith('new')
})
