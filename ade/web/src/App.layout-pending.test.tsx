// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, useEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { WorkspacePanes } from '@/App'
import { useWorkspaceTabs } from '@/hooks/use-workspace-tabs'
import {
  fetchWorkspaceLayout,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'
import { defaultTabs } from '@/lib/workspace-tabs'

const { call } = vi.hoisted(() => ({ call: vi.fn() }))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'browser-1',
    call,
    observe: () => () => {},
    on: () => () => {},
  }),
}))
vi.mock('@/lib/workspace-layout', async (original) => ({
  ...(await original<typeof import('@/lib/workspace-layout')>()),
  fetchWorkspaceLayout: vi.fn(),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: [] }),
}))
vi.mock('@/components/chat/ChatPanel', () => ({
  ChatPanel: () => <span data-screen="chat" />,
}))
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({}))
vi.mock('@/components/PaletteHost', () => ({}))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({}))
vi.mock('@/pages/Configuration', () => ({}))
vi.mock('@/pages/Workers', () => ({
  Workers: () => <span data-screen="workers" />,
}))
vi.mock('@/pages/TracesV2', () => ({
  TracesV2: () => {
    useEffect(() => call('engine::traces::list'), [])
    return <span data-screen="traces" />
  },
}))

/** The panes over the real layout store, as the app mounts them. */
function Workspace() {
  return (
    <WorkspacePanes
      workspace={useWorkspaceTabs()}
      commandsRef={{ current: null }}
      mobilePanelIndex={0}
      onMobilePanelIndexChange={() => {}}
      onPaneInteraction={() => {}}
      onRequestClosePanes={(_tab, _ids, close) => close()}
      onRequestClosePaneTab={(_tab, _id, close) => close()}
    />
  )
}

let host: HTMLDivElement
let root: Root
let answer: {
  resolve: (value: WorkspaceLayoutValue | null) => void
  reject: (error: Error) => void
}
const scrollTo = HTMLElement.prototype.scrollTo

const screens = () =>
  Array.from(host.querySelectorAll<HTMLElement>('[data-screen]')).map(
    (node) => node.dataset.screen,
  )

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () =>
    Object.assign(new EventTarget(), { matches: false }),
  )
  HTMLElement.prototype.scrollTo = vi.fn()
  localStorage.clear()
  sessionStorage.clear()
  call.mockClear()
  vi.mocked(fetchWorkspaceLayout).mockReturnValue(
    new Promise((resolve, reject) => {
      answer = { resolve, reject }
    }),
  )
  host = document.createElement('div')
  root = createRoot(host)
  await act(async () =>
    root.render(
      <QueryClientProvider
        client={
          new QueryClient({ defaultOptions: { queries: { retryDelay: 0 } } })
        }
      >
        <Workspace />
      </QueryClientProvider>,
    ),
  )
})

afterEach(async () => {
  await act(async () => root.unmount())
  HTMLElement.prototype.scrollTo = scrollTo
  vi.unstubAllGlobals()
})

it('opens no pane before the stored layout has arrived, then exactly its panes', async () => {
  expect(screens()).toEqual([])
  expect(call).not.toHaveBeenCalled()
  await act(async () =>
    answer.resolve({
      activeTabId: 'one',
      tabs: [{ columns: 1, id: 'one', screens: ['workers'] }],
    }),
  )
  await vi.waitFor(() => expect(screens()).toEqual(['workers']))
  expect(call).not.toHaveBeenCalled()
})

it('opens the default panes when the server keeps no layouts', async () => {
  await act(async () => answer.resolve(null))
  await vi.waitFor(() => expect(screens()).toEqual(defaultTabs()[0].screens))
})

it('opens the default panes when the layout cannot be read', async () => {
  await act(async () => answer.reject(new Error('timed out')))
  await vi.waitFor(() => expect(screens()).toEqual(defaultTabs()[0].screens))
})
