// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  DEFAULT_APPEARANCE,
  readAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import {
  resetChatsOnScreenForTest,
  setPaneChatShown,
} from '@/lib/chats-on-screen'
import {
  fetchWorkspaceLayout,
  setWorkspaceLayout,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'
import {
  type UseWorkspaceTabsReturn,
  useWorkspaceTabs,
} from './use-workspace-tabs'

vi.mock('@/lib/workspace-layout', async (original) => ({
  ...(await original<typeof import('@/lib/workspace-layout')>()),
  fetchWorkspaceLayout: vi.fn(),
  setWorkspaceLayout: vi.fn(),
}))

let api: UseWorkspaceTabsReturn
let root: Root
let host: HTMLDivElement
let server: WorkspaceLayoutValue

function Probe({ follow }: { follow: boolean }) {
  api = useWorkspaceTabs({
    isSharedScreen: (screen) => screen === 'traces',
    panelsFollowChat: follow,
  })
  return null
}

const client = new QueryClient()
async function render(follow = true) {
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <Probe follow={follow} />
      </QueryClientProvider>,
    ),
  )
  await settle()
}
async function settle() {
  await act(async () => {
    await new Promise((done) => setTimeout(done, 20))
  })
}
async function show(chatId: string) {
  await act(async () => setPaneChatShown('tab-home:pane-chat', chatId))
}
async function open(screen: string) {
  await act(async () => api.openScreen(screen))
  await settle()
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  client.clear()
  resetChatsOnScreenForTest()
  server = {
    tabs: [
      {
        id: 'tab-home',
        columns: 1,
        screens: ['chat'],
        paneIds: ['pane-chat'],
      },
    ],
    activeTabId: 'tab-home',
    somethingNewer: { kept: true },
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
})

afterEach(async () => {
  await act(async () => {
    root.unmount()
    writeAppearance(DEFAULT_APPEARANCE)
  })
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('panels follow the chat on screen', () => {
  it('a switch changes them without writing the shared layout', async () => {
    await render()
    await show('a')
    await open('ext:browser')
    const pane = api.activeTab.paneIds?.[1]
    expect(api.activeTab.screens).toEqual(['chat', 'ext:browser'])
    const writes = vi.mocked(setWorkspaceLayout).mock.calls.length

    await show('b')
    expect(api.activeTab.screens).toEqual(['chat'])
    await show('a')
    expect(api.activeTab.screens).toEqual(['chat', 'ext:browser'])
    expect(api.activeTab.paneIds?.[1]).toBe(pane)
    expect(vi.mocked(setWorkspaceLayout).mock.calls.length).toBe(writes)
    // Its unsaved work stays guarded while the other chat is on screen.
    expect(api.chatPaneIds).toContain(pane)
  })

  it('the stored tabs stay what every reader knows', async () => {
    await render()
    await show('a')
    await open('ext:browser')
    expect((server.tabs as { screens: unknown }[])[0].screens).toEqual(['chat'])
    expect(Object.keys(server.chatPanels as object)).toEqual(['a'])
    expect(server.somethingNewer).toEqual({ kept: true })
  })

  it('a page can be opened for a chat that is not on screen', async () => {
    await render()
    await show('a')
    await act(async () => api.openScreen('ext:browser', { forChat: 'b' }))
    await settle()
    expect(api.activeTab.screens).toEqual(['chat'])
    await show('b')
    expect(api.activeTab.screens).toEqual(['chat', 'ext:browser'])
    await act(async () => api.closeChatPane(api.activeTab.paneIds?.[1] ?? ''))
    await settle()
    expect(api.activeTab.screens).toEqual(['chat'])
  })

  it('it lands in the tab this browser shows, not where another one is', async () => {
    server = {
      ...server,
      tabs: [
        ...(server.tabs as unknown[]),
        { id: 'tab-b', columns: 1, screens: ['traces'], paneIds: ['pane-t'] },
      ],
    }
    await render()
    await show('a')
    await act(async () => api.activateTab('tab-home'))
    server = { ...server, activeTabId: 'tab-b', activatedBy: 'browser' }
    await act(async () => void client.invalidateQueries())
    await settle()
    await act(async () => api.openScreen('ext:ide', { forChat: 'a' }))
    await settle()
    expect((server.tabs as { screens: unknown }[])[1].screens).toEqual([
      'traces',
    ])
    expect(Object.keys(server.chatPanels as object)).toEqual(['a'])
  })

  it('a page every chat shares is not opened again for one of them', async () => {
    server.tabs = [{ id: 'tab-home', columns: 2, screens: ['chat', 'ext:ide'] }]
    await render()
    await show('a')
    await act(async () => api.openScreen('ext:ide', { forChat: 'c' }))
    await settle()
    expect(server.chatPanels ?? {}).toEqual({})
  })

  it('one opened before the server answered is that chat’s too', async () => {
    let answer = () => {}
    vi.mocked(fetchWorkspaceLayout).mockImplementationOnce(
      () =>
        new Promise((done) => {
          answer = () => done(structuredClone(server))
        }),
    )
    await render()
    await act(async () => setPaneChatShown('tab-home:tab-home:pane:0', 'a'))
    await open('ext:browser')
    await show('a')
    await act(async () => answer())
    await settle()
    expect((server.tabs as { screens: unknown }[])[0].screens).toEqual(['chat'])
    expect(Object.keys(server.chatPanels as object)).toEqual(['a'])
  })

  it('a swapped side chat keeps its panels for itself', async () => {
    server.tabs = [
      {
        id: 'tab-home',
        columns: 2,
        screens: ['traces', 'chat:x'],
        paneIds: ['pane-t', 'pane-x'],
      },
    ]
    await render()
    await open('ext:browser')
    await act(async () => api.openScreen('chat:y', { replaces: 'chat:x' }))
    await settle()
    expect(api.activeTab.screens).toEqual(['traces', 'chat:y'])
    expect(Object.keys(server.chatPanels as object)).toEqual(['x'])
  })

  it('the main chat is still opened where it is', async () => {
    server.tabs = [
      { id: 'tab-home', columns: 2, screens: ['chat', 'traces'] },
      { id: 'tab-b', columns: 1, screens: ['chat:b'] },
    ]
    await render()
    await act(async () => api.activateTab('tab-b'))
    await open('chat')
    expect(api.activeTabId).toBe('tab-home')
    expect(api.tabs[1].screens).toEqual(['chat:b'])
  })

  it('off, a page is every chat’s as before', async () => {
    await render(false)
    await show('a')
    await open('ext:browser')
    await show('b')
    expect(api.activeTab.screens).toEqual(['chat', 'ext:browser'])
    expect(server.chatPanels).toBeUndefined()
  })
})

describe('Shared panel width', () => {
  const panelWidth = () => api.activeTab.sizes?.[1]
  const drag = async (width: number) => {
    await act(async () => api.resizeColumns('tab-home', [1 - width, width]))
    await settle()
  }

  const twoPanels = () => ({
    a: {
      at: 1,
      panels: [
        { id: 'one', screen: 'ext:ide', size: 0.2, side: 'right' },
        { id: 'two', screen: 'ext:browser', size: 0.2, side: 'right' },
      ],
    },
  })
  const expectWidths = (widths: number[]) =>
    expect(api.activeTab.sizes).toEqual(
      widths.map((width) => expect.closeTo(width)),
    )

  it('off, each chat keeps the width it was given', async () => {
    await render()
    await show('a')
    await open('ext:browser')
    await drag(0.3)
    await show('b')
    await open('ext:browser')
    await drag(0.7)
    await show('a')
    expect(panelWidth()).toBeCloseTo(0.3)
    expect(readAppearance()).toEqual(DEFAULT_APPEARANCE)
  })

  it('on, a width set in one chat is every chat’s; off, each has its own again', async () => {
    await render()
    await show('a')
    await open('ext:browser')
    await drag(0.3)
    await show('b')
    await open('ext:browser')
    await act(async () => void writeAppearance({ sharedPanelWidth: true }))
    expect(panelWidth()).toBeCloseTo(0.5)
    await drag(0.7)
    expect(panelWidth()).toBeCloseTo(0.7)
    await show('a')
    expect(panelWidth()).toBeCloseTo(0.7)

    await act(async () => void writeAppearance({ sharedPanelWidth: false }))
    expect(panelWidth()).toBeCloseTo(0.3)
    await show('b')
    expect(panelWidth()).toBeCloseTo(0.5)
  })

  it('a drag in a chat with two panels leaves them as wide as they were, together', async () => {
    server.chatPanels = twoPanels()
    await render()
    await show('a')
    await act(
      async () =>
        void writeAppearance({ sharedPanelWidth: true, panelShare: 0.7 }),
    )
    expectWidths([0.3, 0.35, 0.35])
    await act(async () => api.resizeColumns('tab-home', [0.4, 0.25, 0.35]))
    await settle()
    expectWidths([0.4, 0.25, 0.35])
    expect(readAppearance().panelShare).toBeCloseTo(0.6)

    await act(async () => void writeAppearance({ sharedPanelWidth: false }))
    // 40 % again, split the way it was dragged.
    expectWidths([0.6, 0.4 * (25 / 60), 0.4 * (35 / 60)])
  })

  it('a chat’s only panel, given to every chat, stays as wide as it was', async () => {
    await render()
    await show('a')
    await open('ext:browser')
    await act(
      async () =>
        void writeAppearance({ sharedPanelWidth: true, panelShare: 0.7 }),
    )
    const pane = api.activeTab.paneIds?.[1] ?? ''
    await act(async () => api.givePaneToChat('tab-home', pane, null))
    await settle()
    await show('b')
    expect(api.activeTab.screens).toEqual(['chat', 'ext:browser'])
    expect(panelWidth()).toBeCloseTo(0.7)
  })

  it('one of two panels, given to every chat, moves nothing on screen', async () => {
    server.chatPanels = twoPanels()
    await render()
    await show('a')
    await act(
      async () =>
        void writeAppearance({ sharedPanelWidth: true, panelShare: 0.7 }),
    )
    expectWidths([0.3, 0.35, 0.35])
    await act(async () => api.givePaneToChat('tab-home', 'one', null))
    await settle()
    expect(api.activeTab.paneChats).toEqual({ two: 'a' })
    expectWidths([0.3, 0.35, 0.35])
    expect(readAppearance().panelShare).toBeCloseTo(0.35)
  })
})
