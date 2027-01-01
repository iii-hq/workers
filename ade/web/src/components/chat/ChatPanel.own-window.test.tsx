// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { resetChatPanesForTest } from '@/lib/chat-pane-selection'
import { setChatWindowSessionForTests } from '@/lib/chat-window-identity'
import { ChatWindows } from '@/lib/chat-windows'
import { noDrafts } from '@/lib/chat-windows.testkit'
import { ChatWindowsProvider } from '@/lib/chat-windows-context'
import type { Conversation } from '@/types/chat'

/** A main window whose pane is on a chat that is in a window of its own. */

const mocks = vi.hoisted(() => ({ store: {}, composers: 0 }))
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
    mocks.composers += 1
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

class FakeChannel {
  static readonly all = new Set<FakeChannel>()
  onmessage: ((event: { data: unknown }) => void) | null = null
  constructor() {
    FakeChannel.all.add(this)
  }
  /** What waits here was said, and nobody has heard it yet. */
  static readonly said: (() => void)[] = []
  postMessage(data: unknown) {
    for (const other of FakeChannel.all)
      if (other !== this)
        FakeChannel.said.push(() => other.onmessage?.({ data }))
  }
  close() {
    FakeChannel.all.delete(this)
  }
}
/** Everybody hears what was said, and what is said to that. */
const deliver = () =>
  act(async () => {
    for (let next = FakeChannel.said.shift(); next; ) {
      next()
      await Promise.resolve()
      next = FakeChannel.said.shift()
    }
  })

const chat: Conversation = {
  id: 's_1',
  title: 'Fix the login page',
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
}
const drafts = {
  openConversation: vi.fn(),
  ...noDrafts,
}
const windowsOf = (own: string | null) =>
  new ChatWindows({
    own,
    window,
    openChannel: () => new FakeChannel() as unknown as BroadcastChannel,
    become: vi.fn(),
  })
const chatWindow = () =>
  windowsOf('s_1').start({
    ...drafts,
    show: vi.fn(),
    hasUnsavedWork: () => false,
    nothingUnderWay: async () => {},
  })

let root: Root
let host: HTMLElement
const mount = (paneProps: { paneKey?: string; conversationId?: string }) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ChatWindowsProvider windows={windowsOf(null)} store={drafts}>
          <ChatPanel {...paneProps} />
        </ChatWindowsProvider>
      </TooltipProvider>,
    ),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  sessionStorage.clear()
  resetChatPanesForTest()
  mocks.composers = 0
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
  FakeChannel.all.clear()
  FakeChannel.said.length = 0
  setChatWindowSessionForTests(null)
  vi.unstubAllGlobals()
})

it.each([
  ['the chat on show', { paneKey: 'tab:pane' }],
  ['a pane pinned to it', { conversationId: 's_1' }],
])(
  'a main window that starts never draws a composer in %s',
  async (_what, pane) => {
    chatWindow()
    await mount(pane)
    // Nobody has answered yet.
    expect(FakeChannel.said.length).toBeGreaterThan(0)
    expect(host.querySelector('[data-chat-in-its-window]')).not.toBeNull()
    await deliver()
    expect(host.textContent).toContain('This chat is in its own window')
    expect(mocks.composers).toBe(0)
  },
)

it('finds it out by asking where the browser keeps nothing', async () => {
  chatWindow()
  localStorage.clear()
  await mount({ paneKey: 'tab:pane' })
  await deliver()
  expect(host.textContent).toContain('This chat is in its own window')
  expect(host.querySelector('textarea')).toBeNull()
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
  await mount({ conversationId: 's_1' })
  await act(async () => host.querySelector('textarea')?.click())
  expect(beside).toHaveBeenCalledWith('new')
})

it('draws the chat at once when it is nowhere else', async () => {
  await mount({ paneKey: 'tab:pane' })
  expect(host.querySelector('textarea')).not.toBeNull()
})
