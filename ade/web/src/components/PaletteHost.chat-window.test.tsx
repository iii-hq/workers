// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { setChatWindowSessionForTests } from '@/lib/chat-window-identity'
import type { PaletteEntry } from '@/lib/palette/sources'
import type { Conversation } from '@/types/chat'
import { PaletteHost } from './PaletteHost'

const mocks = vi.hoisted(() => ({
  store: {} as Record<string, unknown>,
  entries: [] as unknown[],
  become: vi.fn(),
  open: vi.fn(),
}))
vi.mock('@/lib/chat-window-target', async (original) => ({
  ...(await original<object>()),
  becomeWindow: mocks.become,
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

const chat = (id: string): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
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
    openConversation: mocks.open,
  }
  setChatWindowSessionForTests(own)
  await act(async () =>
    root.render(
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
      />,
    ),
  )
  const entry = (id: string) =>
    (mocks.entries as PaletteEntry[]).find((candidate) => candidate.id === id)
  return entry
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  openScreen.mockReset()
  mocks.open.mockReset()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatWindowSessionForTests(null)
  vi.unstubAllGlobals()
})

it("leads from a chat's window to its places", async () => {
  const entry = await palette('s_1', chat('s_1'))
  entry('chat:other')?.run()
  expect(mocks.open).toHaveBeenLastCalledWith('other')
  entry('action:new-chat')?.run()
  expect(mocks.become).toHaveBeenLastCalledWith('#/', {
    kind: 'dialog',
    dialog: 'new-chat',
  })
  expect(openScreen).not.toHaveBeenCalled()
})

it('opens a chat in the chat pane of a main window, as before', async () => {
  const entry = await palette(null, chat('s_1'))
  entry('chat:other')?.run()
  expect(mocks.store.select).toHaveBeenCalledWith('other')
  expect(openScreen).toHaveBeenCalledWith('chat')
  expect(mocks.open).not.toHaveBeenCalled()
})

it('copies the link to the chat that is open, once it exists', async () => {
  const writeText = vi.fn(async () => {})
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })
  vi.stubGlobal('isSecureContext', true)
  const entry = await palette(null, chat('s_1'))
  entry('action:copy-chat-link')?.run()
  expect(writeText).toHaveBeenCalledWith(`${window.location.origin}/#/chat/s_1`)
  const draft = await palette(null, { ...chat('new'), draft: true })
  expect(draft('action:copy-chat-link')).toBeUndefined()
})
