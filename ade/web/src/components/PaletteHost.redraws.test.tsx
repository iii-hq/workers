// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'

type PaletteProps = ComponentProps<
  typeof import('./CommandPalette')['CommandPalette']
>
const { drawn, store, commands } = vi.hoisted(() => ({
  drawn: [] as PaletteProps[],
  store: { conversations: [] as Conversation[] },
  commands: { enabled: true },
}))
vi.mock('./CommandPalette', async (original) => ({
  ...(await original<object>()),
  CommandPalette: (props: PaletteProps) => {
    drawn.push(props)
    return null
  },
}))
vi.mock('@/components/chat/ModelLibraryHost', () => ({
  ModelLibraryHost: () => null,
}))
vi.mock('@/lib/page-commands', async (original) => {
  const rows = [
    {
      key: 'stop',
      pageId: 'chat',
      bindings: [],
      command: {
        id: 'stop',
        title: 'Stop generating',
        run() {},
        enabled: () => commands.enabled,
      },
    },
  ]
  return { ...(await original<object>()), usePageCommands: () => rows }
})
vi.mock('@/lib/conversations-context', async (original) => {
  const same = {
    select() {},
    createNew: () => 'new',
    active: null,
    backend: { id: 'mock' },
    presentProviders: [],
  }
  return {
    ...(await original<object>()),
    useConversationsCtx: () => ({ ...same, ...store }),
  }
})

import { PaletteHost } from './PaletteHost'

const nothing = () => {}
const same = {
  onOpenChange: nothing,
  openScreen: nothing,
  onOpenSettings: nothing,
  onOpenShortcuts: nothing,
  onThemeChange: nothing,
  theme: 'light' as const,
  workspace: {
    tabs: [{ id: 'tab', columns: 1, screens: [] }] as never,
    activeTabId: 'tab',
    activate: nothing,
    canCreate: true,
    create: nothing,
    close: nothing,
    step: nothing,
    split: nothing,
    focusPane: nothing,
  },
}
const chat = (title: string): Conversation => ({
  id: 'a',
  title,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
})

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
})
afterEach(() => {
  act(() => root.unmount())
  drawn.length = 0
  vi.unstubAllGlobals()
})
/** Every word of a reply is a new list, which draws the host again. */
const show = (open: boolean, title: string) => {
  store.conversations = [chat(title)]
  act(() => root.render(<PaletteHost {...same} open={open} />))
}
const titles = () => drawn.at(-1)?.localEntries.map((entry) => entry.title)

it('a closed palette draws nothing while a reply is written', () => {
  show(false, 'One')
  drawn.length = 0
  show(false, 'One two')
  show(false, 'One two three')
  expect(drawn).toEqual([])
})

it('opens on the chats and commands of that moment, each time', () => {
  show(false, 'Old name')
  show(true, 'New name')
  expect(titles()).toEqual(
    expect.arrayContaining(['New name', 'Stop generating']),
  )
  show(false, 'New name')
  commands.enabled = false
  show(true, 'New name')
  commands.enabled = true
  expect(titles()).toContain('New name')
  expect(titles()).not.toContain('Stop generating')
})
