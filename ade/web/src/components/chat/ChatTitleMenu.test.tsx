// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { MOBILE_LAYOUT_QUERY } from '@/hooks/use-media-query'
import { CHAT_LIST_ARRANGEMENT_KEY } from '@/lib/chat-list-arrangement'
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

let host: HTMLElement
let root: Root
const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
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
const pin = vi.fn(async () => ({}))
const snooze = vi.fn(async () => ({}))
const settle = vi.fn(async () => ({}))
const archive = vi.fn(async (_id: string, archived: boolean) => ({ archived }))
const select = vi.fn()

async function render(active = chat('Parser'), overrides: object = {}) {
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
      </TooltipProvider>,
    ),
  )
}

const click = (element: Element | undefined | null, detail = 1) =>
  act(async () => {
    if (!element) throw new Error('missing control')
    element.dispatchEvent(new MouseEvent('click', { bubbles: true, detail }))
    await vi.advanceTimersByTimeAsync(0)
  })
const title = () => host.querySelector('h2 button[aria-haspopup="menu"]')
const entries = () =>
  [...document.querySelectorAll('[role="menuitem"]')].filter(
    (item) => !item.closest('[data-closed]'),
  )
const item = (name: string) =>
  entries().find((entry) => entry.textContent?.startsWith(name))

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

it('keeps renaming in the title menu with the list a screen away', async () => {
  await render()
  expect(host.querySelector('[data-list-notice]')).toBeNull()
  expect(title()?.textContent).toBe('Parser')
  await click(title())
  expect(entries().map((entry) => entry.textContent)).toEqual([
    'Conversation details',
    'Pin',
    'Snooze',
    'Settle',
    'Archive',
  ])
  await click(item('Conversation details'))
  expect(
    document.querySelector<HTMLInputElement>('[name="conversation-title"]')
      ?.value,
  ).toBe('Parser')
})

it('uses the engine pins and offers Undo above the composer', async () => {
  const ids = ['Parser']
  await render(chat('Parser'), {
    pinning: { available: true, ids, now: () => ids, set: pin },
  })
  await click(title())
  expect(item('Settle')?.textContent).toBe('SettleUnpin it first')
  expect(item('Settle')?.getAttribute('aria-disabled')).toBe('true')
  await click(item('Unpin'))
  expect(pin).toHaveBeenCalledExactlyOnceWith('Parser', null)
  expect(host.querySelector('[data-notice-away]')?.textContent).toContain(
    'Chat unpinned',
  )
  await click(host.querySelector('[data-undo-notice] button'))
  expect(pin).toHaveBeenLastCalledWith('Parser', { above: undefined })
})

it('offers the row’s times and goes on to the next chat', async () => {
  await render()
  await click(title())
  await click(item('Snooze'))
  await act(async () => void (await vi.advanceTimersByTimeAsync(500)))
  expect(item('Custom…')).toBeDefined()
  await click(item('In 1 hour'), 0)
  expect(snooze).toHaveBeenCalledExactlyOnceWith('Parser', {
    until: expect.any(Number),
  })
  expect(currentUndo()?.focus).toBe(true)
  expect(select).toHaveBeenCalledWith('Next')
})

it('offers Wake in place of Snooze while the chat sleeps', async () => {
  await render(chat('Parser', { snoozed: { at: 1 } }))
  await click(title())
  expect(item('Snooze')).toBeUndefined()
  await click(item('Wake'))
  expect(snooze).toHaveBeenCalledExactlyOnceWith('Parser', null)
})

it.each([
  ['Settle', {}, true],
  ['Reopen', { settled: { at: 1 } }, false],
  ['Keep open', { settled: { at: 1 }, status: 'working' }, false],
] as const)('offers %s for the open chat', async (label, extra, to) => {
  await render(chat('Parser', extra))
  await click(title())
  await click(item(label))
  expect(settle).toHaveBeenCalledExactlyOnceWith('Parser', to)
})

it('honours work and approvals below the open chat before archiving', async () => {
  const main = chat('Parser')
  const conversations = [
    main,
    chat('Helper', { parentId: main.id, status: 'working' }),
  ]
  await render(main, { conversations })
  await click(title())
  expect(item('Archive')?.textContent).toBe('ArchiveStill working')
  expect(item('Archive')?.getAttribute('aria-disabled')).toBe('true')
  await render(main, {
    conversations,
    backend: {
      id: 'mock',
      listNeedsYou: async () => new Map([['Helper', 'approval']]),
    },
  })
  expect(item('Snooze')?.textContent).toBe('SnoozeNeeds your approval first')
  await click(item('Archive'))
  expect(archive).not.toHaveBeenCalled()
  const confirm = document.querySelector('[role="alertdialog"]')
  expect(confirm?.textContent).toContain('“Parser” asks')
  await click(
    [...(confirm?.querySelectorAll('button') ?? [])].find(
      (button) => button.textContent === 'Archive',
    ),
  )
  expect(archive).toHaveBeenCalledExactlyOnceWith('Parser', true)
})

it('takes a chat out of the engine archive', async () => {
  const active = chat('Parser')
  await render(active, {
    conversations: [],
    archivedConversations: {
      available: true,
      chats: [active],
      below: [],
      set: archive,
    },
  })
  await click(title())
  expect(entries().map((entry) => entry.textContent)).toEqual([
    'Conversation details',
    'Unarchive',
  ])
  await click(item('Unarchive'))
  expect(archive).toHaveBeenCalledExactlyOnceWith('Parser', false)
})

it('takes a locally filed chat out only in this browser', async () => {
  localStorage.setItem(
    CHAT_LIST_ARRANGEMENT_KEY,
    JSON.stringify({ archivedChats: ['Parser'] }),
  )
  await render()
  await click(title())
  expect(item('Pin')).toBeUndefined()
  expect(item('Settle')).toBeUndefined()
  expect(item('Snooze')).toBeUndefined()
  await click(item('Unarchive'))
  expect(archive).not.toHaveBeenCalled()
  expect(localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY)).not.toContain('Parser')
})

it('omits unsupported actions and still pins in the browser', async () => {
  await render(chat('Parser'), {
    pinning: undefined,
    snoozing: undefined,
    settling: undefined,
  })
  await click(title())
  expect(entries().map((entry) => entry.textContent)).toEqual([
    'Conversation details',
    'Pin',
    'Archive',
  ])
  await click(item('Pin'))
  expect(currentUndo()?.text).toBe('Chat pinned')
  expect(pin).not.toHaveBeenCalled()
})

it.each([
  { draft: true },
  { parentId: 'main' },
  { sessionMetadata: { side_chat_of: 'main', side_chat_keep: true } },
  { sessionMetadata: { read_only: true } },
])('keeps main-chat actions off %j', async (extra) => {
  await render(chat('Parser', extra))
  expect(title()).toBeNull()
})
