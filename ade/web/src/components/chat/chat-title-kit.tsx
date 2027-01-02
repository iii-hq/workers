import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { MOBILE_LAYOUT_QUERY } from '@/hooks/use-media-query'
import { tellListFailure } from '@/lib/list-failure'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({ ctx: {} as Record<string, unknown> }))
vi.mock('@/lib/conversations-context', async (original) => ({
  ...(await original<object>()),
  useConversationsCtx: () => mocks.ctx,
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./ChatAside', async (original) => ({
  ...(await original<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (original) => ({
  ...(await original<object>()),
  MessageList: () => null,
}))

import { ChatPanel } from './ChatPanel'

// The real panel and title, with a second pane when asked for.
export let host: HTMLElement
let root: Root
export const chat = (
  id: string,
  extra: Partial<Conversation> = {},
): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  started: true,
  createdAt: 1,
  updatedAt: Date.now(),
  ...extra,
})
export const pin = vi.fn(async () => ({}))
export const snooze = vi.fn(async () => ({}))
export const settle = vi.fn(async () => ({}))
export const archive = vi.fn(async (_id: string, archived: boolean) => ({
  archived,
}))
export const select = vi.fn()

export async function render(
  active = chat('Parser'),
  overrides: object = {},
  beside?: string,
) {
  mocks.ctx = {
    active,
    activeId: active.id,
    conversations: [active, chat('Next')],
    watchConversation: () => () => {},
    backend: { id: 'mock' },
    harnessStatus: { present: true, loading: false },
    getDraftText: vi.fn(),
    getDraftAttachments: vi.fn(),
    setDraftText: vi.fn(),
    setDraftAttachments: vi.fn(),
    modelOptions: [],
    connectionState: 'connected',
    missingConversationIds: new Set<string>(),
    select,
    createNew: vi.fn(() => 'new'),
    pinning: { available: true, ids: [], now: () => [], set: pin },
    snoozing: { available: true, now: () => ({ at: 1 }), set: snooze },
    settling: { available: true, now: () => ({ at: 1 }), set: settle },
    archivedConversations: {
      available: true,
      chats: [],
      below: [],
      set: archive,
    },
    ...overrides,
  }
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatPanel />
        {beside && <ChatPanel conversationId={beside} />}
      </TooltipProvider>,
    ),
  )
}

beforeEach(() => {
  vi.clearAllMocks()
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query === MOBILE_LAYOUT_QUERY,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  while (currentUndo()) currentUndo()?.undo()
  tellListFailure(null)
  host.remove()
  localStorage.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
