// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { ChatWindows } from '@/lib/chat-windows'
import { noDrafts } from '@/lib/chat-windows.testkit'
import { ChatWindowsProvider } from '@/lib/chat-windows-context'
import type { PaletteEntry } from '@/lib/palette/sources'
import type { Conversation } from '@/types/chat'
import { PaletteHost } from './PaletteHost'

const mocks = vi.hoisted(() => ({
  store: {} as Record<string, unknown>,
  entries: [] as unknown[],
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.store,
}))
vi.mock('@/components/CommandPalette', () => ({
  CommandPalette: ({ localEntries }: { localEntries: unknown[] }) => {
    mocks.entries = localEntries
    return null
  },
}))
vi.mock('@/components/chat/ModelLibraryHost', () => ({
  ModelLibraryHost: () => null,
}))
vi.mock('@/components/workspace/use-screen-options', () => ({
  useScreenOptions: () => ({ screenOptions: [], extPageTitles: new Map() }),
}))

const chat = (id: string, over: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...over,
})
const openScreen = vi.fn()
let root: Root

async function palette(own: string | null, active: Conversation) {
  mocks.store = {
    conversations: [active, chat('other')],
    active,
    select: vi.fn(),
    createNew: vi.fn(),
    backend: { id: 'mock' },
    presentProviders: [],
  }
  const windows = new ChatWindows({
    own,
    window,
    openChannel: () => null,
    become: vi.fn(),
  })
  await act(async () =>
    root.render(
      <ChatWindowsProvider windows={windows} store={noDrafts as never}>
        <PaletteHost
          open
          onOpenChange={vi.fn()}
          openScreen={openScreen}
          workspace={{
            tabs: [{ id: 't', screens: ['chat'] }],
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
        />
      </ChatWindowsProvider>,
    ),
  )
  const entry = (id: string) =>
    (mocks.entries as PaletteEntry[]).find((candidate) => candidate.id === id)
  return { windows, entry }
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('BroadcastChannel', class {})
  openScreen.mockReset()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('opens the chat on show in its own window', async () => {
  const { windows, entry } = await palette(null, chat('s_1'))
  const open = vi.spyOn(windows, 'open').mockImplementation(() => {})
  const row = entry('action:chat-window')
  expect(row).toMatchObject({ title: 'Open in its own window', detail: 's_1' })
  row?.run()
  expect(open).toHaveBeenCalledWith('s_1')
})

it('has no such row for a chat nobody has sent anything in', async () => {
  const { entry } = await palette(null, chat('new', { draft: true }))
  expect(entry('action:chat-window')).toBeUndefined()
})

it("leads from a chat's window to the main one", async () => {
  const { windows, entry } = await palette('s_1', chat('s_1'))
  const goTo = vi.spyOn(windows, 'goTo').mockResolvedValue()
  expect(entry('action:chat-window')?.title).toBe('Return to main window')
  entry('chat:other')?.run()
  expect(goTo).toHaveBeenLastCalledWith({ kind: 'chat', id: 'other' })
  entry('action:new-chat')?.run()
  expect(goTo).toHaveBeenLastCalledWith({ kind: 'dialog', dialog: 'new-chat' })
  // Its own chat is already there; nothing moves in this window.
  goTo.mockClear()
  entry('chat:s_1')?.run()
  expect(goTo).not.toHaveBeenCalled()
  expect(openScreen).not.toHaveBeenCalled()
})
