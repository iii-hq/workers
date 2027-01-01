// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { pendingShownChat } from '@/lib/chat-pane-selection'
import type { PaletteEntry, PaletteLiveSearch } from '@/lib/palette/sources'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  ctx: {} as Record<string, unknown>,
  select: vi.fn(),
  openConversationInPanel: vi.fn(),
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

function render(conversations: Conversation[], open = false) {
  mocks.ctx = {
    conversations,
    select: mocks.select,
    openConversationInPanel: mocks.openConversationInPanel,
    createNew: () => 'fresh',
    active: null,
    backend: { id: 'real' },
    presentProviders: [],
  }
  act(() =>
    root.render(
      <PaletteHost
        open={open}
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
  onRows?: (rows: PaletteEntry[]) => void,
): ReturnType<PaletteLiveSearch> =>
  (mocks.live as PaletteLiveSearch)({
    text,
    signal,
    onRows,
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
    { query: 'older', limit: 100, roots: true, archived: 'exclude' },
    expect.anything(),
  )
})

// Prevents: the forty chats listed without a search being one chat's sub-agents.
it('lists chats and not their sub-agents', () => {
  const agents = Array.from({ length: 40 }, (_, at) =>
    chat(`agent-${at}`, { parentId: 'busy', spawnedBy: 'agent' }),
  )
  render([...agents, chat('busy'), chat('other')])
  const rows = mocks.local as PaletteEntry[]
  const ids = rows.filter((row) => row.kind === 'chat').map((row) => row.id)
  expect(ids).toEqual(['chat:busy', 'chat:other'])
})

// Prevents: an archived chat that only scrolling through the archive finds.
it('finds archived chats too, says so, and opens one in its own panel', async () => {
  render([chat('new')])
  const hit = (id: string, extra: object = {}) => ({
    session_id: id,
    root_session_id: id,
    title: id,
    updated_at: 1,
    matched_in: 'title',
    title_ranges: [],
    ...extra,
  })
  // Newer ones that are no chat of their own must not use up its places.
  const beside = Array.from({ length: 12 }, (_, at) =>
    hit(`beside-${at}`, { relation: 'side_chat', parent_session_id: 'put' }),
  )
  mocks.call.mockImplementation(async (id: string, input) => {
    if (id !== 'session::search')
      return { meta: { metadata: { side_chat_of: 'put' } } }
    // One from before the archive leaves `archived` unread and answers with all.
    return input.archived === 'only'
      ? { results: [hit('old'), ...beside, hit('put')] }
      : { results: [hit('old')] }
  })
  const { entries: rows, more } = await search('older')
  expect(rows.map((row) => row.title)).toEqual(['old'])
  expect(rows[0].meta).not.toContain('Archived')
  const archive = await more
  expect(archive?.capped).toBe(false)
  const archived = archive?.entries ?? []
  expect(archived.map((row) => row.title)).toEqual(['put'])
  expect(archived[0].meta).toMatch(/^Archived · /)
  expect(archived[0].icon).toBeDefined()
  archived[0].run()
  expect(mocks.openConversationInPanel).toHaveBeenCalledWith('put')
  expect(mocks.select).not.toHaveBeenCalled()
})

// "No results" for a chat in the archive, with nothing that says why.
it('says that the archive could not be searched, and logs it unless it was typed past', async () => {
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
  render([chat('new')])
  mocks.call.mockImplementation(async (_: string, input) => {
    if (input.archived === 'only') throw new Error('offline')
    return { results: [] }
  })
  const missed = 'Couldn’t search the archive.'
  expect(await (await search('older')).more).toMatchObject({ missed })
  expect(warn).toHaveBeenCalledTimes(1)
  const typedPast = new AbortController()
  const { more } = await search('older', typedPast.signal)
  typedPast.abort()
  await more
  expect(warn).toHaveBeenCalledTimes(1)
  warn.mockRestore()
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
  // The settings among the results ask for things of their own.
  const reads = mocks.call.mock.calls.filter(([id]) => id === 'session::get')
  expect(reads).toEqual([])
})

it('shows what it knows at once, and reads a chat once while it is open', async () => {
  const hit = (session_id: string, extra: object) => ({
    session_id,
    title: session_id,
    updated_at: 1,
    matched_in: 'title',
    title_ranges: [],
    ...extra,
  })
  mocks.call.mockImplementation(async (id: string) =>
    id === 'session::search'
      ? {
          results: [
            hit('sub', { parent_session_id: 'new', relation: 'subagent' }),
            hit('old', { root_session_id: 'old' }),
          ],
        }
      : { meta: { session_id: 'sub', metadata: { parent_session_id: 'new' } } },
  )
  const reads = () =>
    mocks.call.mock.calls.filter(([id]) => id === 'session::get').length
  const titles = (rows: PaletteEntry[]) => rows.map((row) => row.title)
  render([chat('new')], true)
  const first: string[][] = []
  const { entries } = await search('older', undefined, (rows) => {
    first.push(titles(rows))
  })
  expect(first).toEqual([['old']])
  expect(titles(entries)).toEqual(['sub', 'old'])
  await search('older ones')
  expect(reads()).toBe(1)
  render([chat('new')], false)
  render([chat('new')], true)
  await search('older')
  expect(reads()).toBe(2)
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
  expect(await search('older')).toMatchObject({ entries: [], unread: 1 })
  expect(warn).toHaveBeenCalledTimes(1)
  late = typedPast
  await search('older', typedPast.signal)
  expect(warn).toHaveBeenCalledTimes(1)
  warn.mockRestore()
})

it('opens a new chat also where the chat page has to mount for it', () => {
  render([chat('new')])
  const rows = mocks.local as PaletteEntry[]
  rows.find((row) => row.id === 'action:new-chat')?.run()
  expect(pendingShownChat()).toBe('fresh')
})
