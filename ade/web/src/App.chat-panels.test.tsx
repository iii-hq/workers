// @vitest-environment jsdom

import type { PageRenderProps } from '@iii-dev/console-ui'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import {
  act,
  type ComponentProps,
  useContext,
  useLayoutEffect,
  useState,
} from 'react'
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
import { ClosedPagesContext } from '@/lib/closed-pages'
import { publishSessionParents } from '@/lib/session-parents'
import { registerExtPage } from '@/lib/ui-slots'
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
vi.mock('@/components/chat/ChatPanel', () => ({
  ChatPanel: () => {
    closedPages = useContext(ClosedPagesContext)
    return null
  },
}))
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({}))
vi.mock('@/components/PaletteHost', () => ({}))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({}))
vi.mock('@/components/workspace/PaneTabStrip', () => ({
  PaneTabStrip: () => null,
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
let closedPages: ComponentProps<typeof ClosedPagesContext.Provider>['value']
let server: WorkspaceLayoutValue
let root: Root
let closeIde: (() => void) | undefined
let unregister: () => void

function Ide({ onRequestClose }: PageRenderProps) {
  useLayoutEffect(() => {
    closeIde = onRequestClose
  }, [onRequestClose])
  return null
}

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
      onRequestClosePaneTab={vi.fn()}
    />
  )
}

async function run(action: () => void) {
  await act(async () => action())
  await act(async () => {
    await new Promise((done) => setTimeout(done, 20))
  })
}

async function wait(ms: number) {
  await act(async () => {
    await new Promise((done) => setTimeout(done, ms))
  })
}

/** Show the workspace on a phone or a desktop, without motion by default. */
async function render(phone: boolean, motion = false) {
  vi.stubGlobal('matchMedia', (query: string) =>
    Object.assign(new EventTarget(), {
      matches: query.includes('reduced-motion')
        ? !motion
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
  // The workspace tab this browser tab had chosen last.
  window.sessionStorage.clear()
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
  unregister = registerExtPage({
    id: 'ide',
    title: 'IDE',
    scope: 'ide',
    path: 'ide',
    render: Ide,
  })
  root = createRoot(document.createElement('div'))
})

afterEach(async () => {
  await act(async () => root.unmount())
  publishSessionParents([])
  unregister()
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

it('a page brought back is in front on a phone', async () => {
  publishSessionParents([{ id: 'b', parent: 'a', since: 1 }])
  await render(true)
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'b' }))
  await run(() => closeIde?.())
  expect(workspace.activeTab.screens).toEqual(['chat'])
  expect(closedPages.elsewhere('a')).toEqual([{ page: 'ext:ide', owner: 'b' }])
  expect(mobilePanel).toBe(0)
  await run(() => closedPages.bringBack('a', 'ext:ide'))
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  expect(mobilePanel).toBe(1)
})

it('a sub-agent keeps its page when its own chat comes while the panel closes', async () => {
  publishSessionParents([{ id: 'b', parent: 'a', since: 1 }])
  await render(false, true)
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'b' }))
  // The panel has arrived, then it leaves, and the chat changes under it.
  await wait(500)
  await run(() => closeIde?.())
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  await run(() => setPaneChatShown('home:pane-chat', 'b'))
  await wait(500)
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  await run(() => setPaneChatShown('home:pane-chat', 'a'))
  expect(workspace.activeTab.screens).toEqual(['chat'])
})
