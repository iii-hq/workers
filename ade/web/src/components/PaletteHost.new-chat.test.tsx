// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { PaletteEntry } from '@/lib/palette/sources'

const seen = vi.hoisted(() => ({ entries: [] as PaletteEntry[] }))
vi.mock('@/components/CommandPalette', () => ({
  CommandPalette: ({ localEntries }: { localEntries: PaletteEntry[] }) => {
    seen.entries = localEntries
    return null
  },
}))
vi.mock('@/components/RegistrySearch', () => ({
  RegistrySearch: () => null,
  useRegistryProviders: () => ({ workers: null }),
}))
vi.mock('@/components/chat/ModelLibraryHost', () => ({
  ModelLibraryHost: () => null,
}))
vi.mock('@/components/workspace/use-screen-options', () => ({
  useScreenOptions: () => ({ screenOptions: [], extPageTitles: {} }),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({
    conversations: [],
    select: vi.fn(),
    active: null,
    backend: { id: 'mock' },
    presentProviders: [],
  }),
}))

import { onChatDialogRequest } from '@/lib/chat-requests'
import { PaletteHost } from './PaletteHost'

it('New chat does what the button does: it opens the chat and asks', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const tab = { id: 'tab', columns: [], panes: [], screens: [] }
  const openScreen = vi.fn()
  const requested = vi.fn()
  const off = onChatDialogRequest(requested)
  const root = createRoot(document.createElement('div'))
  await act(async () =>
    root.render(
      <PaletteHost
        open
        onOpenChange={vi.fn()}
        openScreen={openScreen}
        workspace={{ tabs: [tab], activeTabId: 'tab', activeTab: tab } as never}
        onOpenSettings={vi.fn()}
        onOpenShortcuts={vi.fn()}
        theme="dark"
        onThemeChange={vi.fn()}
      />,
    ),
  )
  seen.entries.find((entry) => entry.id === 'action:new-chat')?.run()
  expect(openScreen).toHaveBeenCalledWith('chat')
  expect(requested).toHaveBeenCalledWith('new-chat')
  off()
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})
