// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { registerExtPage } from '@/lib/ui-slots'
import {
  fetchWorkspaceLayout,
  setWorkspaceLayout,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'
import { defaultTabs } from '@/lib/workspace-tabs'
import {
  type UseWorkspaceTabsReturn,
  useWorkspaceTabs,
} from './use-workspace-tabs'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/workspace-layout', async (original) => ({
  ...(await original<typeof import('@/lib/workspace-layout')>()),
  fetchWorkspaceLayout: vi.fn(),
  setWorkspaceLayout: vi.fn(),
}))

let api: UseWorkspaceTabsReturn
let root: Root
let server: WorkspaceLayoutValue
let unregister: (() => void) | undefined

function Probe() {
  api = useWorkspaceTabs()
  return null
}
const settle = () =>
  act(async () => {
    await new Promise((done) => setTimeout(done, 20))
  })
/** The worker's script arrives, as it does after the first paint. */
const arrives = async (opensFirst: boolean) => {
  await act(async () => {
    unregister = registerExtPage({
      id: 'page-a',
      title: 'Page A',
      scope: 'worker-a',
      path: 'worker-a/page.js',
      render: () => null,
      ...(opensFirst && { opensFirst }),
    })
  })
  await settle()
}
const screens = () => api.tabs.map((tab) => tab.screens)
const active = (hasBeenActive: boolean) =>
  Object.defineProperty(navigator, 'userActivation', {
    configurable: true,
    value: { hasBeenActive },
  })

beforeEach(async () => {
  sessionStorage.clear()
  localStorage.clear()
  active(false)
  server = {}
  vi.mocked(getIiiClient).mockResolvedValue({
    browserId: 'browser-1',
    on: () => () => {},
    observe: () => () => {},
  } as never)
  vi.mocked(fetchWorkspaceLayout).mockImplementation(async () => server)
  vi.mocked(setWorkspaceLayout).mockImplementation(async (next) => {
    server = next
  })
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  unregister?.()
  unregister = undefined
  vi.clearAllMocks()
})
const mount = async () => {
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <Probe />
      </QueryClientProvider>,
    ),
  )
  await settle()
}

describe('a page that opens first', () => {
  it('is the first tab when there is nothing to come back to, with the chat beside it', async () => {
    await mount()
    expect(api.tabs).toEqual(defaultTabs())
    await arrives(true)
    expect(screens()).toEqual([['ext:page-a'], ['chat']])
    expect(api.activeTab.screens).toEqual(['ext:page-a'])
    // Stored: the next browser and the ADE worker see the same strip.
    expect(server.tabs).toEqual(api.tabs)
    expect(setWorkspaceLayout).toHaveBeenCalledTimes(1)
  })

  it('leaves the tabs a person has as they are', async () => {
    server = {
      tabs: [{ id: 'tab-1', columns: 1, screens: ['traces'] }],
      activeTabId: 'tab-1',
    }
    await mount()
    await arrives(true)
    expect(screens()).toEqual([['traces']])
    expect(setWorkspaceLayout).not.toHaveBeenCalled()
  })

  it('does not take the chat from who already started to write', async () => {
    await mount()
    active(true)
    await arrives(true)
    expect(screens()).toEqual([['ext:page-a'], ['chat', 'traces']])
    expect(api.activeTab.screens).toEqual(['chat', 'traces'])
  })

  it('without such a page the Console opens as ever, and writes nothing', async () => {
    await mount()
    await arrives(false)
    expect(api.tabs).toEqual(defaultTabs())
    expect(setWorkspaceLayout).not.toHaveBeenCalled()
  })

  it('a store that refuses the write is asked once', async () => {
    vi.mocked(setWorkspaceLayout).mockRejectedValue(new Error('refused'))
    await mount()
    await arrives(true)
    await settle()
    expect(setWorkspaceLayout).toHaveBeenCalledTimes(1)
  })
})
