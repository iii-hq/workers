// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  useConversationsCtx: vi.fn(),
  discard: (_id: string) => {},
}))

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, true],
}))
vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: () => true,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: ({
    onDiscardDraft,
  }: {
    onDiscardDraft: (id: string, keyboard: boolean) => void
  }) => {
    mocks.discard = (id) => onDiscardDraft(id, false)
    return <div data-sidebar />
  },
}))
vi.mock('./ChatView', () => ({
  ChatView: ({
    conversation,
    onBack,
  }: {
    conversation: Conversation
    onBack?: () => void
  }) => (
    <button
      type="button"
      data-chat-conversation-id={conversation.id}
      onClick={onBack}
    />
  ),
}))

import { TooltipProvider } from '@/components/shadcn/tooltip'
import { currentUndo } from '@/lib/undo-offers'
import { ChatPanel } from './ChatPanel'

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

it('stays on the list when two discarded drafts come back at once', async () => {
  let ids = ['closed', 'open']
  let activeId = 'open'
  const discardDraft = (id: string) => {
    const before = { ids, activeId }
    const wasOpen = id === activeId
    ids = ids.filter((other) => other !== id)
    if (wasOpen) {
      ids = ['blank', ...ids]
      activeId = 'blank'
    }
    return {
      replacement: wasOpen ? 'blank' : null,
      undo: () => {
        ids = before.ids
        activeId = before.activeId
      },
      commit: () => {},
    }
  }
  /** What changes the chats, and the panel after it. */
  const then = (change: () => void) =>
    act(async () => {
      change()
      const conversations = ids.map((id) => ({
        id,
        title: id,
        model: null,
        messages: [],
        hydrated: true,
        createdAt: 1,
        updatedAt: 1,
      }))
      mocks.useConversationsCtx.mockReturnValue({
        conversations,
        activeId,
        active: conversations.find((c) => c.id === activeId),
        watchConversation: vi.fn(() => vi.fn()),
        backend: {},
        modelOptions: [],
        connectionState: 'connected',
        missingConversationIds: new Set<string>(),
        discardDraft,
      })
      // A fresh element, so the panel reads the mocked context again.
      root.render(
        <TooltipProvider>
          <ChatPanel density="dock" />
        </TooltipProvider>,
      )
    })
  const chat = () =>
    host.querySelector<HTMLButtonElement>('[data-chat-conversation-id]')

  await then(() => {})
  await then(() => chat()?.click())
  expect(chat()).toBeNull()
  await then(() => mocks.discard('closed'))
  await then(() => mocks.discard('open'))
  expect(chat()).toBeNull()
  expect(currentUndo()?.text).toBe('2 drafts discarded')
  await then(() => currentUndo()?.undo())
  expect(activeId).toBe('open')
  expect(chat()).toBeNull()
})
