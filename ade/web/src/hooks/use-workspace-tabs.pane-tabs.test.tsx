// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  fetchWorkspaceLayout,
  setWorkspaceLayout,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'
import {
  type UseWorkspaceTabsReturn,
  useWorkspaceTabs,
} from './use-workspace-tabs'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: vi.fn(async () => ({
    browserId: 'browser-1',
    on: () => () => {},
    observe: () => () => {},
  })),
}))
vi.mock('@/lib/workspace-layout', async (original) => ({
  ...(await original<typeof import('@/lib/workspace-layout')>()),
  fetchWorkspaceLayout: vi.fn(),
  setWorkspaceLayout: vi.fn(),
}))

let api: UseWorkspaceTabsReturn
let root: Root
let host: HTMLDivElement
let server: WorkspaceLayoutValue

function Probe() {
  api = useWorkspaceTabs()
  return null
}

async function settle() {
  await act(async () => {
    await new Promise((done) => setTimeout(done, 20))
  })
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  sessionStorage.clear()
  vi.spyOn(document, 'hasFocus').mockReturnValue(true)
  server = {
    tabs: [
      {
        id: 'tab-home',
        columns: 2,
        screens: ['chat', 'traces'],
        paneIds: ['pane-chat', 'pane-side'],
      },
    ],
    activeTabId: 'tab-home',
  }
  vi.mocked(fetchWorkspaceLayout).mockImplementation(async () =>
    structuredClone(server),
  )
  vi.mocked(setWorkspaceLayout).mockImplementation(async (value) => {
    server = structuredClone(value)
  })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <Probe />
      </QueryClientProvider>,
    ),
  )
  await settle()
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const side = () => api.tabs[0].paneTabs?.['pane-side'] ?? []

describe('pages opened from a chat', () => {
  it('open as tabs in the pane beside it, kept on the server', async () => {
    await act(async () => api.openScreen('ext:ide'))
    await settle()
    await act(async () => api.openScreen('ext:browser'))
    await settle()
    expect(api.tabs[0].columns).toBe(2)
    expect(api.tabs[0].screens).toEqual(['chat', 'ext:browser'])
    expect(side().map((entry) => entry.screen)).toEqual([
      'traces',
      'ext:ide',
      'ext:browser',
    ])
    expect((server.tabs as unknown[])[0]).toEqual(
      expect.objectContaining({ paneTabs: api.tabs[0].paneTabs }),
    )
  })

  it('bring an open one to the front instead of opening it twice', async () => {
    await act(async () => api.openScreen('ext:ide'))
    await settle()
    await act(async () => api.openScreen('ext:browser'))
    await settle()
    await act(async () => api.openScreen('ext:ide'))
    await settle()
    expect(side()).toHaveLength(3)
    expect(api.tabs[0].screens[1]).toBe('ext:ide')
  })

  it('switch, reorder and close with the nearest tab coming up', async () => {
    await act(async () => api.openScreen('ext:ide'))
    await settle()
    await act(async () => api.openScreen('ext:browser'))
    await settle()
    const [traces, ide, browser] = side()
    await act(async () => api.activatePaneTab('tab-home', 'pane-side', ide.id))
    await settle()
    expect(api.tabs[0].screens[1]).toBe('ext:ide')
    await act(async () => api.movePaneTab('tab-home', 'pane-side', 0, 2))
    await settle()
    expect(side().map((entry) => entry.id)).toEqual([
      ide.id,
      browser.id,
      traces.id,
    ])
    await act(async () => api.closePaneTab('tab-home', 'pane-side', ide.id))
    await settle()
    expect(api.tabs[0].screens[1]).toBe('ext:browser')
    expect(side().map((entry) => entry.id)).toEqual([browser.id, traces.id])
  })

  it('still split off a pane when nothing sits beside the chat', async () => {
    await act(async () => api.createTab({ columns: 1, screens: ['chat'] }))
    await settle()
    await act(async () => api.openScreen('ext:ide'))
    await settle()
    expect(api.activeTab.screens).toEqual(['chat', 'ext:ide'])
    await act(async () => api.openScreen('ext:browser'))
    await settle()
    expect(api.activeTab.columns).toBe(2)
    expect(api.activeTab.screens).toEqual(['chat', 'ext:browser'])
  })
})
