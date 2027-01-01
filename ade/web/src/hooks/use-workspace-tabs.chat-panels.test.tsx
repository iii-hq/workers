// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi,
} from 'vitest'
import {
  resetChatsOnScreenForTest,
  setPaneChatShown,
} from '@/lib/chats-on-screen'
import { publishSessionParents } from '@/lib/session-parents'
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
/** What was asked of the layout store is answered. The clock is the test's own. */
async function settle() {
  await act(() => vi.advanceTimersByTimeAsync(20))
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
  vi.useFakeTimers()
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
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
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

  it('a chat opens a page of its own where its sub-agent has the same one', async () => {
    const theirs = {
      at: 1,
      panels: [{ id: 'pane-s', screen: 'ext:ide', size: 0.5, side: 'right' }],
    }
    server.chatPanels = { sub: theirs }
    publishSessionParents([{ id: 'sub', parent: 'a', since: 1 }])
    onTestFinished(() => publishSessionParents([]))
    await render()
    await show('a')
    expect(api.activeTab.paneIds).toEqual(['pane-chat', 'pane-s'])
    await open('ext:ide')
    // The sub-agent's steps back, and is still there beside the sub-agent.
    expect(api.activeTab.screens).toEqual(['chat', 'ext:ide'])
    expect(api.activeTab.paneIds).not.toContain('pane-s')
    expect(server.chatPanels).toMatchObject({ a: {}, sub: theirs })
    await show('sub')
    expect(api.activeTab.paneIds).toEqual(['pane-chat', 'pane-s'])
  })

  describe('with a sub-agent’s browser beside it', () => {
    beforeEach(async () => {
      publishSessionParents([{ id: 'sub', parent: 'a', since: 1 }])
      server.chatPanels = {
        sub: {
          at: 1,
          panels: [
            { id: 'pane-s', screen: 'ext:browser', size: 0.5, side: 'right' },
          ],
        },
      }
    })
    afterEach(() => publishSessionParents([]))

    it('a chat keeps its room when it opens another page', async () => {
      await render()
      await show('a')
      await open('ext:ide')
      expect(api.activeTab.screens).toHaveLength(3)
      for (const size of api.activeTab.sizes ?? [])
        expect(size).toBeGreaterThan(0.25)
    })

    it('and when the sub-agent has that page too, in the same panel', async () => {
      const theirs = {
        id: 'pane-s',
        screen: 'ext:ide',
        size: 0.5,
        side: 'right',
        tabs: [
          { id: 'pane-s', screen: 'ext:ide' },
          { id: 'tab-web', screen: 'ext:browser' },
        ],
      }
      server.chatPanels = { sub: { at: 1, panels: [theirs] } }
      await render()
      await show('a')
      expect(api.activeTab.screens).toEqual(['chat', 'ext:ide'])
      await open('ext:ide')
      // Beside the chat's own the sub-agent's shows what is left.
      expect([...api.activeTab.screens].sort()).toEqual([
        'chat',
        'ext:browser',
        'ext:ide',
      ])
      expect(api.activeTab.paneChats?.['pane-s']).toBe('sub')
      for (const size of api.activeTab.sizes ?? [])
        expect(size).toBeGreaterThan(0.25)
      const { size: _size, ...same } = theirs
      expect(server.chatPanels).toMatchObject({ sub: { panels: [same] } })
      await show('sub')
      expect(api.activeTab.screens).toEqual(['chat', 'ext:ide'])
    })

    it('whatever another workspace tab shows', async () => {
      server.tabs = [
        ...(server.tabs as unknown[]),
        { id: 'tab-b', columns: 1, screens: ['chat:sub'], paneIds: ['p-b'] },
      ]
      await render()
      await show('a')
      await open('ext:ide')
      expect(api.activeTab.screens).toHaveLength(3)
      for (const size of api.activeTab.sizes ?? [])
        expect(size).toBeGreaterThan(0.25)
    })

    it('a chat opened from that browser stands next to it', async () => {
      server.tabs = [
        {
          id: 'tab-home',
          columns: 2,
          screens: ['chat:a', 'traces'],
          paneIds: ['pane-a', 'pane-t'],
        },
        { id: 'tab-b', columns: 1, screens: ['chat'], paneIds: ['pane-c'] },
      ]
      await render()
      await act(async () =>
        api.openScreen('chat', { forChat: 'a', relativeTo: 'ext:browser' }),
      )
      await settle()
      expect(api.activeTabId).toBe('tab-home')
      const { screens } = api.activeTab
      expect(screens.indexOf('chat')).toBe(screens.indexOf('ext:browser') + 1)
    })

    it('beside a side chat’s column, that one’s panels stay there', async () => {
      publishSessionParents([{ id: 'x', parent: 'a', since: 1 }])
      const theirs = {
        at: 1,
        panels: [
          {
            id: 'pane-x-web',
            screen: 'ext:browser',
            size: 0.25,
            side: 'right',
          },
        ],
      }
      server.chatPanels = { x: theirs }
      server.tabs = [
        {
          id: 'tab-home',
          columns: 2,
          screens: ['chat:a', 'chat:x'],
          paneIds: ['pane-a', 'pane-x'],
        },
      ]
      await render()
      await act(async () => api.openScreen('ext:ide', { forChat: 'a' }))
      await settle()
      expect(api.activeTab.screens).toEqual([
        'chat:a',
        'ext:ide',
        'chat:x',
        'ext:browser',
      ])
      expect(api.activeTab.paneChats?.['pane-x-web']).toBe('x')
      expect(server.chatPanels).toMatchObject({ x: theirs })
    })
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
