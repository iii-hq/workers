// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  useConversationsCtx: vi.fn(),
  matches: new Set<string>(),
  held: vi.fn(),
}))

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
}))
vi.mock('@/lib/phone-shell', () => ({
  useHoldPhoneBar: mocks.held,
  usePhoneBack: vi.fn(),
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, false],
}))
vi.mock('@/hooks/use-media-query', () => ({
  MOBILE_LAYOUT_QUERY: 'phone',
  SPLIT_LAYOUT_QUERY: 'split',
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: (query: string) => mocks.matches.has(query),
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: (props: {
    narrow?: boolean
    split?: boolean
    onClose?: () => void
  }) => (
    <div
      data-list=""
      data-page={props.narrow ? '' : undefined}
      data-split={props.split ? '' : undefined}
      data-closable={props.onClose ? '' : undefined}
    />
  ),
}))
vi.mock('./ChatView', () => ({
  ChatView: (props: { onBack?: () => void; onRequestClose?: () => void }) => (
    <div
      data-chat=""
      data-back={props.onBack ? '' : undefined}
      data-closable={props.onRequestClose ? '' : undefined}
    />
  ),
}))

import { TooltipProvider } from '@/components/shadcn/tooltip'
import { chatPaneKey, resetChatPanesForTest } from '@/lib/chat-pane-selection'
import { ChatPanel } from './ChatPanel'

const chat: Conversation = {
  id: 'chat-a',
  title: 'chat-a',
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
}

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetChatPanesForTest()
  mocks.held.mockClear()
  mocks.useConversationsCtx.mockImplementation(() => ({
    conversations: [chat],
    activeId: chat.id,
    active: chat,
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
    missingConversationIds: new Set(),
  }))
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  mocks.matches.clear()
  vi.unstubAllGlobals()
})

function open(...layout: string[]) {
  for (const query of layout) mocks.matches.add(query)
  act(() =>
    root.render(
      <TooltipProvider>
        <ChatPanel
          density="dock"
          paneKey={chatPaneKey('tab', 'pane')}
          onRequestClose={() => {}}
        />
      </TooltipProvider>,
    ),
  )
  return {
    list: host.querySelector('[data-list]'),
    view: host.querySelector('[data-chat]'),
  }
}

it('keeps the list beside the open chat on a phone opened sideways', () => {
  const { list, view } = open('phone', 'split')
  // The phone's own list, which marks the open chat and has nowhere to close.
  expect(list?.matches('[data-page][data-split]:not([data-closable])')).toBe(
    true,
  )
  // Nothing to go back to, and no pane to close: the list stands there.
  expect(view?.matches(':not([data-back], [data-closable])')).toBe(true)
  // The bar stays on show.
  expect(mocks.held).toHaveBeenLastCalledWith(false)
})

it('shows one of the two at a time on any other phone', () => {
  const { list, view } = open('phone')
  expect([list, view].filter(Boolean)).toHaveLength(1)
})
