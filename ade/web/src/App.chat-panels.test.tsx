// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, type ComponentProps, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { WorkspacePanes } from '@/App'
import {
  type UseWorkspaceTabsReturn,
  useWorkspaceTabs,
} from '@/hooks/use-workspace-tabs'
import { isSharedScreen } from '@/lib/chat-panels'
import {
  resetChatsOnScreenForTest,
  setPaneChatShown,
} from '@/lib/chats-on-screen'
import { subscribePanelOpen } from '@/lib/panel-context'
import {
  fetchWorkspaceLayout,
  setWorkspaceLayout,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'

vi.mock('@/lib/workspace-layout', async (original) => ({
  ...(await original<typeof import('@/lib/workspace-layout')>()),
  fetchWorkspaceLayout: vi.fn(),
  setWorkspaceLayout: vi.fn(),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: [] }),
}))
const chatPane = vi.hoisted(() => ({
  actions: undefined as import('@/lib/pane-actions').PaneActions | undefined,
}))
vi.mock('@/components/chat/ChatPanel', async () => {
  const { usePaneActions } = await import('@/lib/pane-actions')
  return {
    ChatPanel: () => {
      chatPane.actions = usePaneActions()
      return null
    },
  }
})
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({}))
vi.mock('@/components/PaletteHost', () => ({}))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({}))
// As the real strip does, a tab carries its page's id.
vi.mock('@/components/workspace/PaneTabStrip', () => ({
  PaneTabStrip: ({ tabs }: { tabs: readonly { id: string }[] }) =>
    tabs.map(({ id }) => <div key={id} role="tab" data-pane-tab-id={id} />),
}))
vi.mock('@/components/workspace/pane-controls', () => ({
  PanelDragHandle: () => null,
  ResizeHandle: () => null,
  EdgeAddZone: () => null,
}))
vi.mock('@/pages/Configuration', () => ({}))
vi.mock('@/pages/Workers', () => ({}))
vi.mock('@/pages/TracesV2', () => ({ TracesV2: () => null }))

const commandsRef: ComponentProps<typeof WorkspacePanes>['commandsRef'] = {
  current: null,
}
let workspace: UseWorkspaceTabsReturn
let mobilePanel: number
let server: WorkspaceLayoutValue
let root: Root

function Panes() {
  workspace = useWorkspaceTabs({ isSharedScreen })
  const [index, setIndex] = useState(0)
  mobilePanel = index
  return (
    <WorkspacePanes
      workspace={workspace}
      commandsRef={commandsRef}
      mobilePanelIndex={index}
      onMobilePanelIndexChange={setIndex}
      onPaneInteraction={vi.fn()}
      onRequestClosePanes={(_tab, _ids, close) => close()}
      onRequestClosePaneTab={(_tab, _id, close) => close()}
    />
  )
}

async function run(action: () => void) {
  await act(async () => action())
  await act(async () => {
    await new Promise((done) => setTimeout(done, 20))
  })
}

/** Show the workspace on a phone or a desktop, without motion. */
async function render(phone: boolean) {
  vi.stubGlobal('matchMedia', (query: string) =>
    Object.assign(new EventTarget(), {
      matches: query.includes('reduced-motion')
        ? true
        : query === '(width < 40rem)'
          ? phone
          : !phone,
    }),
  )
  await run(() =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <Panes />
      </QueryClientProvider>,
    ),
  )
}

const scrollTo = HTMLElement.prototype.scrollTo

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  HTMLElement.prototype.scrollTo = vi.fn()
  resetChatsOnScreenForTest()
  server = {
    tabs: [
      { id: 'home', columns: 1, screens: ['chat'], paneIds: ['pane-chat'] },
      { id: 'other', columns: 1, screens: ['chat:c'], paneIds: ['pane-c'] },
    ],
    activeTabId: 'home',
  }
  setPaneChatShown('home:pane-chat', 'a')
  vi.mocked(fetchWorkspaceLayout).mockImplementation(async () =>
    structuredClone(server),
  )
  vi.mocked(setWorkspaceLayout).mockImplementation(async (value) => {
    server = structuredClone(value)
  })
  // In the document, so that the focus can move.
  const container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  HTMLElement.prototype.scrollTo = scrollTo
  vi.unstubAllGlobals()
})

it('a phone shows what was opened, a chat too', async () => {
  await render(true)
  // A chat more on screen is another arrangement, not a reason to go back.
  await run(() => commandsRef.current?.openScreen('chat:x'))
  expect(workspace.activeTab.screens).toEqual(['chat', 'chat:x'])
  expect(mobilePanel).toBe(1)
  await run(() => commandsRef.current?.openScreen('ext:ide'))
  expect(workspace.activeTab.screens[mobilePanel]).toBe('ext:ide')
})

it('a page opened for a chat off screen does not hold up the next one', async () => {
  await render(false)
  // The second open waits for the first, and its tab is left meanwhile.
  await run(() => {
    commandsRef.current?.openScreen('traces')
    commandsRef.current?.openScreen('ext:ide', { forChat: 'b' })
    workspace.activateTab('other')
  })
  expect(Object.keys(server.chatPanels as object)).toEqual(['b'])
  await run(() => commandsRef.current?.openScreen('ext:browser'))
  expect(workspace.activeTab.screens).toEqual(['chat:c', 'ext:browser'])
})

it("a chat's button opens its page beside it, closes it, and gives the keyboard back", async () => {
  await render(false)
  // What the app does with a page somebody opened.
  const off = subscribePanelOpen(({ pageId, conversationId }) =>
    commandsRef.current?.openScreen(`ext:${pageId}`, {
      forChat: conversationId ?? undefined,
    }),
  )
  await run(() => workspace.activateTab('home'))
  const panels = () => (server.chatPanels ?? {}) as Record<string, unknown>
  await run(() => chatPane.actions?.togglePage('ext:ide'))
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  expect(Object.keys(panels())).toEqual(['a'])
  expect(chatPane.actions?.openScreens).toContain('ext:ide')

  // A column further right is not where the keyboard goes.
  await run(() =>
    commandsRef.current?.split('right', {
      paneId: workspace.activeTab.paneIds?.at(-1) ?? '',
      screen: 'traces',
    }),
  )
  expect(workspace.activeTab.screens).toHaveLength(3)
  const panel = (column: number) =>
    document.querySelector<HTMLElement>(`[data-workspace-panel="${column}"]`)
  const at = workspace.activeTab.screens.indexOf('ext:ide')
  panel(at)?.focus()
  expect(document.activeElement).toBe(panel(at))
  await run(() => chatPane.actions?.togglePage('ext:ide'))
  expect(workspace.activeTab.screens).not.toContain('ext:ide')
  expect(document.activeElement).toBe(
    panel(workspace.activeTab.screens.indexOf('chat')),
  )
  expect(panels()).toEqual({})
  off()
})

it('a page closed from inside its pane tab gives the keyboard back to the chat', async () => {
  await render(false)
  await run(() => workspace.activateTab('home'))
  await run(() =>
    commandsRef.current?.openScreen('ext:browser', { forChat: 'a' }),
  )
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'a' }))
  expect(document.querySelectorAll('[role="tab"]')).toHaveLength(2)
  const shown = document
    .querySelector('[data-workspace-panel="1"]')
    ?.querySelector('[data-pane-tab-shown]')
  const inside = shown?.appendChild(document.createElement('button'))
  inside?.focus()
  expect(document.activeElement).toBe(inside)
  await run(() => chatPane.actions?.togglePage('ext:ide'))
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:browser'])
  expect(document.activeElement).toBe(
    document.querySelector('[data-workspace-panel="0"]'),
  )
})
