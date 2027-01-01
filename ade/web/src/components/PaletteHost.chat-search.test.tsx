// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { pendingShownChat } from '@/lib/chat-pane-selection'
import { onChatDialogRequest } from '@/lib/chat-requests'
import type { PaletteEntry, PaletteLiveSearch } from '@/lib/palette/sources'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  ctx: {} as Record<string, unknown>,
  select: vi.fn(),
  call: vi.fn(),
  live: undefined as unknown,
  local: undefined as unknown,
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.ctx,
}))
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<typeof import('@/lib/iii-client')>()),
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/components/chat/ModelLibraryHost', () => ({
  ModelLibraryHost: () => null,
}))
vi.mock('@/components/CommandPalette', () => ({
  CommandPalette: (props: { liveSearch: unknown; localEntries: unknown }) => {
    mocks.live = props.liveSearch
    mocks.local = props.localEntries
    return null
  },
}))

import { PaletteHost } from './PaletteHost'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: false,
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

const openScreen = vi.fn()
let root: Root

function render(conversations: Conversation[]) {
  mocks.ctx = {
    conversations,
    select: mocks.select,
    active: null,
    backend: { id: 'real' },
    presentProviders: [],
  }
  act(() =>
    root.render(
      <PaletteHost
        open={false}
        onOpenChange={vi.fn()}
        openScreen={openScreen}
        workspace={{
          tabs: [{ id: 't', panes: [], screens: [] } as never],
          activeTabId: 't',
          activate: vi.fn(),
          canCreate: true,
          create: vi.fn(),
          close: vi.fn(),
          step: vi.fn(),
          split: vi.fn(),
          focusPane: vi.fn(),
        }}
        onOpenSettings={vi.fn()}
        onOpenShortcuts={vi.fn()}
        theme="light"
        onThemeChange={vi.fn()}
      />,
    ),
  )
}

const search = (
  text: string,
  signal = new AbortController().signal,
): ReturnType<PaletteLiveSearch> =>
  (mocks.live as PaletteLiveSearch)({
    text,
    signal,
  } as never)

beforeEach(() => {
  ;(
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = true
  root = createRoot(document.createElement('div'))
  mocks.call.mockImplementation(async (id: string) =>
    id === 'session::search'
      ? {
          results: [
            {
              session_id: 'old',
              root_session_id: 'old',
              title: 'Older than the list',
              updated_at: 1,
              matched_in: 'title',
              title_ranges: [],
            },
          ],
        }
      : null,
  )
})
afterEach(() => {
  act(() => root.unmount())
  vi.clearAllMocks()
})

it('finds and opens a chat the sidebar has not loaded', async () => {
  render([chat('new')])
  const { entries: rows } = await search('older')
  expect(rows.map((row) => row.title)).toEqual(['Older than the list'])
  rows[0].run()
  expect(mocks.select).toHaveBeenCalledWith('old')
  // A chat pane that mounts for it shows this chat, not its last one.
  expect(pendingShownChat()).toBe('old')
  expect(openScreen).toHaveBeenCalledWith('chat')
  // Side chats go afterwards, so it asks for all the server gives.
  expect(mocks.call).toHaveBeenCalledWith(
    'session::search',
    { query: 'older', limit: 100, archived: 'exclude' },
    expect.anything(),
  )
})

it('does not start the search over while a chat streams', () => {
  render([chat('new')])
  const before = mocks.live
  render([chat('new', { updatedAt: 2 })])
  expect(mocks.live).toBe(before)
})

it('reads nothing more for a search typed past', async () => {
  render([chat('new')])
  mocks.call.mockResolvedValue({
    results: [
      {
        session_id: 'sub',
        parent_session_id: 'above',
        title: 'sub',
        updated_at: 1,
        matched_in: 'title',
        title_ranges: [],
      },
    ],
  })
  expect(await search('older', AbortSignal.abort())).toEqual({
    entries: [],
    unread: 0,
  })
  // The palette reads the projects too; the search asked for no chat above.
  const asked = mocks.call.mock.calls.map(([id]) => id)
  expect(asked.filter((id) => id === 'session::search')).toHaveLength(1)
  expect(asked).not.toContain('session::get')
})

it('counts a match it could not read, and logs it unless it was typed past', async () => {
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
  render([chat('new')])
  const typedPast = new AbortController()
  let late: AbortController | undefined
  mocks.call.mockImplementation(async (id: string) => {
    if (id === 'session::search')
      return {
        results: [
          {
            session_id: 'sub',
            parent_session_id: 'above',
            title: 'sub',
            updated_at: 1,
            matched_in: 'title',
            title_ranges: [],
          },
        ],
      }
    late?.abort()
    throw new Error('offline')
  })
  expect(await search('older')).toEqual({ entries: [], unread: 1 })
  expect(warn).toHaveBeenCalledTimes(1)
  late = typedPast
  await search('older', typedPast.signal)
  expect(warn).toHaveBeenCalledTimes(1)
  warn.mockRestore()
})

it('asks for a new chat also where the chat page has to mount for it', () => {
  render([chat('new')])
  const rows = mocks.local as PaletteEntry[]
  rows.find((row) => row.id === 'action:new-chat')?.run()
  expect(openScreen).toHaveBeenCalledWith('chat')
  // The page mounts now: the request has waited for it, and it asks which
  // project the chat is for.
  const asked = vi.fn()
  onChatDialogRequest(asked)()
  expect(asked).toHaveBeenCalledWith('new-chat')
})
