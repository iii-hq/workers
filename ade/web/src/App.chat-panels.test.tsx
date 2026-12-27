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
import {
  DEFAULT_APPEARANCE,
  readAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import { isSharedScreen } from '@/lib/chat-panels'
import {
  resetChatsOnScreenForTest,
  setPaneChatShown,
} from '@/lib/chats-on-screen'
import {
  fetchWorkspaceLayout,
  setWorkspaceLayout,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'

type Divider = ComponentProps<
  typeof import('@/components/workspace/pane-controls').ResizeHandle
>
const { dividers } = vi.hoisted(() => ({ dividers: [] as Divider[] }))

vi.mock('@/lib/workspace-layout', async (original) => ({
  ...(await original<typeof import('@/lib/workspace-layout')>()),
  fetchWorkspaceLayout: vi.fn(),
  setWorkspaceLayout: vi.fn(),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: [] }),
}))
vi.mock('@/components/chat/ChatPanel', () => ({ ChatPanel: () => null }))
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({}))
vi.mock('@/components/PaletteHost', () => ({}))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({}))
vi.mock('@/components/workspace/PaneTabStrip', () => ({
  PaneTabStrip: () => null,
}))
vi.mock('@/components/workspace/pane-controls', () => ({
  PanelDragHandle: () => null,
  ResizeHandle: (props: Divider) => {
    dividers.push(props)
    return null
  },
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
  dividers.length = 0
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
  root = createRoot(document.createElement('div'))
})

afterEach(async () => {
  await act(async () => {
    root.unmount()
    writeAppearance(DEFAULT_APPEARANCE)
  })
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

it('with one width for every chat a divider stops where it is kept', async () => {
  server.tabs = [
    {
      id: 'home',
      columns: 2,
      screens: ['traces', 'chat'],
      paneIds: ['pane-traces', 'pane-chat'],
      sizes: [0.08, 0.22],
    },
  ]
  server.chatPanels = {
    a: {
      at: 1,
      panels: [{ id: 'ide', screen: 'ext:ide', size: 0.5, side: 'right' }],
    },
  }
  writeAppearance({ sharedPanelWidth: true, panelShare: 0.7 })
  await render(false)
  const expectWidths = (widths: number[]) =>
    expect(workspace.activeTab.sizes).toEqual(
      widths.map((width) => expect.closeTo(width)),
    )
  expectWidths([0.12, 0.18, 0.7])
  // The one between the chat and its panel, drawn last.
  await run(() => dividers.at(-1)?.onResize(-0.1))
  await run(() => dividers.at(-1)?.onCommit())
  expectWidths([0.12, 0.12, 0.76])
  expect(readAppearance().panelShare).toBeCloseTo(0.76)

  // The drag is over: a width from elsewhere is drawn. It leaves half the tab,
  // split between Traces and the chat as they are stored.
  await run(() => void writeAppearance({ panelShare: 0.5 }))
  expect(dividers.at(-1)?.value).toBeCloseTo(50 * (0.22 / 0.3))
})
