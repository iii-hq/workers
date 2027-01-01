// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({ useConversationsCtx: vi.fn() }))

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
}))
// A desktop pane under the narrow threshold; not a phone.
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, true],
}))
vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: () => false,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: (props: {
    seenFailures?: ReadonlySet<string>
    finishedUnseen?: ReadonlySet<string>
  }) => (
    <div
      data-sidebar
      data-seen={[...(props.seenFailures ?? [])].join()}
      data-finished={[...(props.finishedUnseen ?? [])].join()}
    />
  ),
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
import { ChatPanel } from './ChatPanel'

// A fresh element each time, so a re-render reads the mocked context again.
const panel = (visible = true) => (
  <TooltipProvider>
    <ChatPanel density="dock" visible={visible} />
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
    archivedConversations: { chats: [], below: [] },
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

  it('leaves a failure unseen until its pane tab is shown', async () => {
    localStorage.clear()
    const context = ctx(['behind'], 'behind')
    context.conversations[0].status = 'error'
    mocks.useConversationsCtx.mockReturnValue(context)
    const seen = () =>
      JSON.parse(localStorage.getItem('iii-chat-seen-failures') ?? '{}')
    await act(async () => root?.render(panel(false)))
    expect(shown('behind')).toBe(true)
    expect(seen()).not.toHaveProperty('behind')
    await act(async () => root?.render(panel(true)))
    expect(seen()).toHaveProperty('behind', 1)
  })

  it('counts neither a failure nor a reply as seen while the list covers the chat', async () => {
    localStorage.clear()
    const status = async (value: Conversation['status']) => {
      const context = ctx(['current'], 'current')
      context.conversations[0].status = value
      mocks.useConversationsCtx.mockReturnValue(context)
      await act(async () => root?.render(panel()))
      return host.querySelector<HTMLElement>('[data-sidebar]')?.dataset
    }
    await onTheList(['current'], 'current')
    await status('working')
    expect((await status('error'))?.seen).toBe('')
    await status('working')
    expect((await status('done'))?.finished).toBe('current')
  })

  it('shows a failure from while the connection was gone, once it is read', async () => {
    localStorage.setItem('iii-chat-seen-failures', '{"failed":10}')
    const seen = async (
      updatedAt: number,
      connection: Record<string, unknown>,
    ) => {
      const context = { ...ctx(['open', 'failed'], 'open'), ...connection }
      Object.assign(context.conversations[1], { status: 'error', updatedAt })
      mocks.useConversationsCtx.mockReturnValue(context)
      await act(async () => root?.render(panel()))
      return host.querySelector<HTMLElement>('[data-sidebar]')?.dataset.seen
    }
    await onTheList(['open'], 'open')
    expect(await seen(10, {})).toBe('failed')
    expect(await seen(10, { connectionState: 'reconnecting' })).toBe('failed')
    // Connected again, and the old list stands until it was read.
    expect(await seen(10, { conversationsLoading: true })).toBe('failed')
    expect(await seen(500, { conversationsLoading: false })).toBe('')
  })
})
