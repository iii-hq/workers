// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  useConversationsCtx: vi.fn(),
  isPhone: false,
  discard: (_id: string) => {},
}))

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
}))
// A desktop pane under the narrow threshold; a phone only where a test says so.
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, true],
}))
vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: () => mocks.isPhone,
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
import { requestChatShown } from '@/lib/chat-requests'
import { currentUndo } from '@/lib/undo-offers'
import { ChatPanel } from './ChatPanel'

// A fresh element each time, so a re-render reads the mocked context again.
const panel = () => (
  <TooltipProvider>
    <ChatPanel density="dock" />
  </TooltipProvider>
)

function conversation(id: string): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    hydrated: true,
    createdAt: 1,
    updatedAt: 1,
  }
}

function ctx(ids: string[], activeId: string | null) {
  const conversations = ids.map(conversation)
  return {
    conversations,
    activeId,
    active: conversations.find((c) => c.id === activeId) ?? null,
    watchConversation: vi.fn(() => vi.fn()),
    createNew: vi.fn(),
    select: vi.fn(),
    rename: vi.fn(),
    remove: vi.fn(),
    setModel: vi.fn(),
    setWorkingDir: vi.fn(),
    appendMessage: vi.fn(),
    updateMessage: vi.fn(),
    compactConversation: vi.fn(),
    backend: {},
    modelOptions: [],
    catalogLoading: false,
    connectionState: 'connected',
    missingConversationIds: new Set<string>(),
  }
}

let root: Root | null = null
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  mocks.isPhone = false
  if (root) await act(async () => root?.unmount())
  root = null
  host.remove()
})

/** Open `activeId`, then go back to the session list. */
async function onTheList(ids: string[], activeId: string) {
  mocks.useConversationsCtx.mockReturnValue(ctx(ids, activeId))
  await act(async () => root?.render(panel()))
  await act(async () =>
    host
      .querySelector<HTMLButtonElement>('[data-chat-conversation-id]')
      ?.click(),
  )
  expect(host.querySelector('[data-chat-conversation-id]')).toBeNull()
}

async function rerender(ids: string[], activeId: string | null) {
  mocks.useConversationsCtx.mockReturnValue(ctx(ids, activeId))
  await act(async () => root?.render(panel()))
}

/** What an outside open does: select the chat and ask for it to be shown. */
async function openFromOutside(ids: string[], activeId: string) {
  mocks.useConversationsCtx.mockReturnValue(ctx(ids, activeId))
  await act(async () => {
    requestChatShown(activeId)
    root?.render(panel())
  })
}

const shown = (id: string) =>
  host.querySelector(`[data-chat-conversation-id="${id}"]`) !== null

describe('ChatPanel in a narrow desktop pane', () => {
  it('follows a chat opened from outside (a setup wizard example) out of the list', async () => {
    await onTheList(['older', 'current'], 'current')
    await openFromOutside(['example', 'older', 'current'], 'example')
    expect(shown('example')).toBe(true)
  })

  it('follows it even when every chat was deleted first (no previous chat)', async () => {
    await onTheList(['current'], 'current')
    await rerender([], null)
    expect(host.querySelector('[data-chat-conversation-id]')).toBeNull()
    await openFromOutside(['example'], 'example')
    expect(shown('example')).toBe(true)
  })

  it('stays on the list when the open chat is deleted from it', async () => {
    await onTheList(['older', 'current'], 'current')
    // A deletion clears the active chat, then the next one is picked.
    await rerender(['older'], null)
    await rerender(['older'], 'older')
    expect(host.querySelector('[data-chat-conversation-id]')).toBeNull()
  })
})

describe('ChatPanel on a phone', () => {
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
    const show = () =>
      mocks.useConversationsCtx.mockReturnValue({
        ...ctx(ids, activeId),
        discardDraft,
      })
    /** What changes the chats, and the panel after it. */
    const then = (change: () => void) =>
      act(async () => {
        change()
        show()
        root?.render(panel())
      })
    mocks.isPhone = true
    await onTheList(ids, activeId)
    await then(() => {})
    await then(() => mocks.discard('closed'))
    await then(() => mocks.discard('open'))
    expect(shown('blank')).toBe(false)
    expect(currentUndo()?.text).toBe('2 drafts discarded')
    await then(() => currentUndo()?.undo())
    expect(activeId).toBe('open')
    expect(shown('open')).toBe(false)
  })
})
