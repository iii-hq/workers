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
import { expandPane, showAllPanes } from '@/lib/full-pane'
import { subscribePanelOpen } from '@/lib/panel-context'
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
const chatPane = vi.hoisted(() => ({
  actions: undefined as import('@/lib/pane-actions').PaneActions | undefined,
}))
vi.mock('@/components/chat/ChatPanel', async () => {
  const { usePaneActions } = await import('@/lib/pane-actions')
  return {
    ChatPanel: () => {
      chatPane.actions = usePaneActions()
      closedPages = useContext(ClosedPagesContext)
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
    tabs.map(({ id }) => (
      <div key={id} role="tab" tabIndex={-1} data-pane-tab-id={id} />
    )),
}))
vi.mock('@/components/workspace/pane-controls', () => ({
  ExpandedPaneBar: () => null,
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
let host: HTMLElement
let closePage: Record<string, (() => void) | undefined>
let unregister: (() => void)[]

function pageNamed(id: string) {
  return function Page({ onRequestClose }: PageRenderProps) {
    useLayoutEffect(() => {
      closePage[id] = onRequestClose
    }, [onRequestClose])
    return (
      <button type="button" data-autofocus>
        {id}
      </button>
    )
  }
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
      onRequestClosePaneTab={(_tab, _id, close) => close()}
    />
  )
}

/** The clock is the test's own: nothing here waits for real time. */
const pass = () => act(() => vi.advanceTimersByTimeAsync(20))

async function run(action: () => void) {
  await act(async () => action())
  await pass()
}

/** Until `check` holds, with what happens meanwhile drawn. */
async function until(check: () => void) {
  for (let left = 200; ; left--) {
    // An `act` for each look: React draws nothing until one has ended.
    await pass()
    try {
      return check()
    } catch (error) {
      if (left === 0) throw error
    }
  }
}

/** Until no panel is on its way in or out. */
const atRest = () =>
  until(() =>
    expect(
      host.querySelectorAll(
        '[data-motion-state]:not([data-motion-state=idle])',
      ),
    ).toHaveLength(0),
  )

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
  vi.useFakeTimers()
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
  closePage = {}
  unregister = ['ide', 'browser'].map((id) =>
    registerExtPage({
      id,
      title: id,
      scope: id,
      path: id,
      render: pageNamed(id),
    }),
  )
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  publishSessionParents([])
  for (const remove of unregister) remove()
  host.remove()
  HTMLElement.prototype.scrollTo = scrollTo
  vi.useRealTimers()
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

it("a sub-agent's page gives the keyboard back to the chat it stands beside", async () => {
  publishSessionParents([{ id: 'b', parent: 'a', since: 1 }])
  await render(false)
  await run(() => workspace.activateTab('home'))
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'b' }))
  await run(() =>
    commandsRef.current?.split('right', {
      paneId: workspace.activeTab.paneIds?.at(-1) ?? '',
      screen: 'traces',
    }),
  )
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide', 'traces'])
  const panel = (column: number) =>
    document.querySelector<HTMLElement>(`[data-workspace-panel="${column}"]`)
  panel(1)?.focus()
  expect(document.activeElement).toBe(panel(1))
  await run(() => closePage.ide?.())
  expect(workspace.activeTab.screens).toEqual(['chat', 'traces'])
  expect(document.activeElement).toBe(panel(0))
})

it('the button shows a page that is out of sight instead of closing it', async () => {
  await render(false)
  const opened = vi.fn()
  const off = subscribePanelOpen(opened)
  await run(() => workspace.activateTab('home'))
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'a' }))
  const [chat] = workspace.activeTab.paneIds ?? []
  await run(() => expandPane(workspace.activeTab, chat))
  await run(() => chatPane.actions?.togglePage('ext:ide'))
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  expect(opened).toHaveBeenCalledOnce()
  await run(showAllPanes)
  await run(() => chatPane.actions?.togglePage('ext:ide'))
  expect(workspace.activeTab.screens).toEqual(['chat'])
  expect(opened).toHaveBeenCalledOnce()
  off()
})

it('a page brought back is in front on a phone', async () => {
  publishSessionParents([{ id: 'b', parent: 'a', since: 1 }])
  await render(true)
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'b' }))
  await run(() => closePage.ide?.())
  expect(workspace.activeTab.screens).toEqual(['chat'])
  expect(closedPages.elsewhere('a')).toEqual([{ page: 'ext:ide', owner: 'b' }])
  expect(mobilePanel).toBe(0)
  // A panel that isn't on the screen yet can't take the focus in a browser.
  const hidden: boolean[] = []
  host.addEventListener('focusin', ({ target }) =>
    hidden.push(!!(target as Element).closest('.max-sm\\:hidden')),
  )
  await run(() => closedPages.bringBack('a', 'ext:ide'))
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  expect(mobilePanel).toBe(1)
  expect(document.activeElement?.textContent).toBe('ide')
  expect(hidden).toEqual([false])
})

it('a page brought back behind another one comes in front', async () => {
  publishSessionParents([{ id: 'b', parent: 'a', since: 1 }])
  const tabs = ['ide', 'browser'].map((id) => ({
    id: `tab-${id}`,
    screen: `ext:${id}`,
  }))
  server.chatPanels = {
    b: {
      at: 1,
      panels: [
        { id: 'p', screen: 'ext:browser', size: 0.5, side: 'right', tabs },
      ],
    },
  }
  server.chatClosedPages = { a: { at: 1, pages: ['ext:ide'] } }
  await render(false)
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:browser'])
  await run(() => closedPages.bringBack('a', 'ext:ide'))
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  expect(document.activeElement?.textContent).toBe('ide')
})

it('a sub-agent keeps its page when its own chat comes while the panel closes', async () => {
  publishSessionParents([{ id: 'b', parent: 'a', since: 1 }])
  await render(false, true)
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'b' }))
  // The panel has arrived, then it leaves, and the chat changes under it.
  await atRest()
  await run(() => closePage.ide?.())
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  await run(() => setPaneChatShown('home:pane-chat', 'b'))
  await atRest()
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  await run(() => setPaneChatShown('home:pane-chat', 'a'))
  expect(workspace.activeTab.screens).toEqual(['chat'])
})

it('a close that waits its turn counts where it was asked for', async () => {
  publishSessionParents([{ id: 'b', parent: 'a', since: 1 }])
  await render(false, true)
  await run(() => commandsRef.current?.openScreen('ext:browser'))
  await atRest()
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'b' }))
  await atRest()
  expect(workspace.activeTab.screens).toHaveLength(3)
  // The second one waits for the first; then the chat and the tab are left.
  await run(() => closePage.browser?.())
  await run(() => closePage.ide?.())
  await run(() => {
    setPaneChatShown('home:pane-chat', 'b')
    workspace.activateTab('other')
  })
  await until(() => {
    expect(Object.keys(server.chatPanels as object)).toEqual(['b'])
    expect(server.chatClosedPages).toMatchObject({ a: { pages: ['ext:ide'] } })
  })
})

it('an open that waits its turn is for the chat it was asked from', async () => {
  await render(false, true)
  await run(() => {
    commandsRef.current?.openScreen('traces')
    commandsRef.current?.openScreen('ext:ide')
    setPaneChatShown('home:pane-chat', 'b')
  })
  await until(() =>
    expect(Object.keys((server.chatPanels ?? {}) as object)).toEqual(['a']),
  )
})

it('a phone shows what was opened for a part of the chat on screen', async () => {
  publishSessionParents([{ id: 'b', parent: 'a', since: 1 }])
  await render(true)
  await run(() => commandsRef.current?.openScreen('ext:ide', { forChat: 'b' }))
  expect(workspace.activeTab.screens).toEqual(['chat', 'ext:ide'])
  expect(mobilePanel).toBe(1)
})
