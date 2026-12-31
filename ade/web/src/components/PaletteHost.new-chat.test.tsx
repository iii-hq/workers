// @vitest-environment jsdom
import { act, type ComponentProps, type ReactElement } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { PaletteEntry } from '@/lib/palette/sources'

const seen = vi.hoisted(() => ({
  entries: [] as PaletteEntry[],
  page: null as ReactElement<{ source?: string }> | null,
}))
const world = vi.hoisted(() => ({ active: null as object | null }))
vi.mock('@/lib/backend/folders', async (original) => ({
  ...(await original<typeof import('@/lib/backend/folders')>()),
  recentFolderPaths: () => ['/w/api'],
}))
vi.mock('@/components/CommandPalette', () => ({
  CommandPalette: ({
    localEntries,
    page,
  }: {
    localEntries: PaletteEntry[]
    page: { content: typeof seen.page } | null
  }) => {
    seen.entries = localEntries
    seen.page = page?.content ?? null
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
    active: world.active,
    backend: { id: 'mock' },
    presentProviders: [],
  }),
}))

import { onChatDialogRequest, onProjectChatRequest } from '@/lib/chat-requests'
import { PaletteHost } from './PaletteHost'

async function show(
  props: Partial<ComponentProps<typeof PaletteHost>>,
): Promise<() => Promise<void>> {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const tab = { id: 'tab', columns: [], panes: [], screens: [] }
  const root = createRoot(document.createElement('div'))
  await act(async () =>
    root.render(
      <PaletteHost
        open
        onOpenChange={vi.fn()}
        openScreen={vi.fn()}
        workspace={{ tabs: [tab], activeTabId: 'tab', activeTab: tab } as never}
        onOpenSettings={vi.fn()}
        onOpenShortcuts={vi.fn()}
        theme="dark"
        onThemeChange={vi.fn()}
        {...props}
      />,
    ),
  )
  return async () => {
    await act(async () => root.unmount())
    vi.unstubAllGlobals()
  }
}

it('New chat does what the button does: it opens the chat and asks', async () => {
  const openScreen = vi.fn()
  const requested = vi.fn()
  const off = onChatDialogRequest(requested)
  const close = await show({ openScreen })
  seen.entries.find((entry) => entry.id === 'action:new-chat')?.run()
  expect(openScreen).toHaveBeenCalledWith('chat')
  expect(requested).toHaveBeenCalledWith('new-chat')
  off()
  await close()
})

it('Add project begins at the source it was asked for', async () => {
  const close = await show({ page: { page: 'add-project', source: 'gitlab' } })
  expect(seen.page?.props.source).toBe('gitlab')
  await close()
})

it('starts a chat without a project, and none "in" a project while none is open', async () => {
  const asked = vi.fn()
  const off = onChatDialogRequest(asked)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const tab = { id: 'tab', columns: [], panes: [], screens: [] }
  const root = createRoot(document.createElement('div'))
  await act(async () =>
    root.render(
      <PaletteHost
        open
        onOpenChange={vi.fn()}
        openScreen={vi.fn()}
        workspace={{ tabs: [tab], activeTabId: 'tab', activeTab: tab } as never}
        onOpenSettings={vi.fn()}
        onOpenShortcuts={vi.fn()}
        theme="dark"
        onThemeChange={vi.fn()}
      />,
    ),
  )
  const row = (id: string) => seen.entries.find((entry) => entry.id === id)
  expect(row('action:new-chat-here')).toBeUndefined()
  row('action:new-chat-without-project')?.run()
  expect(asked).toHaveBeenLastCalledWith('new-chat-without-project')
  off()
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('starts one in the folder it names, whatever chat the pane shows', async () => {
  world.active = { id: 'sent', workingDir: '/w/api' }
  const asked = vi.fn()
  const off = onProjectChatRequest(asked)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const tab = { id: 'tab', columns: [], panes: [], screens: [] }
  const root = createRoot(document.createElement('div'))
  await act(async () =>
    root.render(
      <PaletteHost
        open
        onOpenChange={vi.fn()}
        openScreen={vi.fn()}
        workspace={{ tabs: [tab], activeTabId: 'tab', activeTab: tab } as never}
        onOpenSettings={vi.fn()}
        onOpenShortcuts={vi.fn()}
        theme="dark"
        onThemeChange={vi.fn()}
      />,
    ),
  )
  const row = (id: string) => seen.entries.find((entry) => entry.id === id)
  expect(row('action:new-chat-here')?.title).toBe('New chat in api')
  row('action:new-chat-here')?.run()
  expect(asked).toHaveBeenCalledWith({ folder: '/w/api' })
  world.active = null
  off()
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})
