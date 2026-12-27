import { describe, expect, it } from 'vitest'
import {
  type ChatPanels,
  columnForChat,
  MAX_CHATS_WITH_PANELS,
  parseChatPanels,
  type ShownChats,
  withoutPanel,
  withPaneChat,
  withPanelOpened,
  withPanelsOf,
} from './chat-panels'
import { inChatView, projectTab } from './chat-panels-view'
import {
  paneTabsOf,
  withPaneTabActivated,
  withScreenInPaneTabs,
} from './pane-tabs'
import {
  type TabScreen,
  tabPaneIds,
  tabSizes,
  type WorkspaceState,
  type WorkspaceTab,
  withOnlyPane,
  withPaneMoved,
  withPaneRemoved,
  withPaneSplit,
  withTabSizes,
  withWorkspaceScreenOpened,
} from './workspace-tabs'

const SHARED = new Set<TabScreen>(['traces', 'workers', 'ext:kanban'])
const isShared = (screen: TabScreen) => SHARED.has(screen)

const alone: WorkspaceTab = {
  id: 'home',
  columns: 1,
  screens: ['chat'],
  paneIds: ['p-chat'],
}
const withTraces: WorkspaceTab = {
  id: 'home',
  columns: 2,
  screens: ['chat', 'traces'],
  paneIds: ['p-chat', 'p-side'],
}
const start = (tab: WorkspaceTab): WorkspaceState => ({
  tabs: [tab],
  activeTabId: tab.id,
})
const showing = (chatId: string): ShownChats => ({
  home: [{ paneId: 'p-chat', chatId }],
})

let made = 0
/** Open a page the way the workspace does: a pane's tab, else a column. */
function open(state: WorkspaceState, chatId: string, screen: TabScreen) {
  return edit(state, chatId, (drawn) => {
    const forChat = isShared(screen) ? undefined : chatId
    const id = `made-${++made}`
    const tabbed = withScreenInPaneTabs(
      drawn.tabs,
      'home',
      screen,
      { forChat },
      () => id,
    )
    return {
      ...drawn,
      ...(tabbed ??
        withWorkspaceScreenOpened(
          drawn.tabs,
          'home',
          screen,
          () => 'other',
          () => id,
        )),
    }
  })
}
function edit(
  state: WorkspaceState,
  chatId: string,
  update: (state: WorkspaceState) => WorkspaceState,
) {
  return inChatView(update, {
    shown: showing(chatId),
    asking: chatId,
    isShared,
  })(state)
}
const editTab = (
  state: WorkspaceState,
  chatId: string,
  update: (tab: WorkspaceTab) => WorkspaceTab,
) =>
  edit(state, chatId, (drawn) => ({ ...drawn, tabs: drawn.tabs.map(update) }))
const drawn = (state: WorkspaceState, chatId: string) =>
  projectTab(state.tabs[0], state.chatPanels ?? {}, showing(chatId).home)
const screensOf = (state: WorkspaceState, chatId: string) =>
  drawn(state, chatId).screens

describe('a page opened from a chat', () => {
  it('is beside that chat only, and comes back as the same pane', () => {
    const opened = open(start(alone), 'a', 'ext:browser')
    expect(screensOf(opened, 'a')).toEqual(['chat', 'ext:browser'])
    expect(screensOf(opened, 'b')).toEqual(['chat'])
    // Nothing of it is in the tab every browser and the ADE worker read.
    expect(opened.tabs[0].screens).toEqual(['chat'])

    const both = open(opened, 'b', 'ext:browser')
    const paneOf = (chatId: string) => tabPaneIds(drawn(both, chatId))[1]
    expect(paneOf('a')).toBe(tabPaneIds(drawn(opened, 'a'))[1])
    expect(paneOf('b')).not.toBe(paneOf('a'))
  })

  it('stands beside a page every chat shares, never inside its pane', () => {
    const state = open(start(withTraces), 'a', 'ext:ide')
    expect(screensOf(state, 'a')).toEqual(['chat', 'ext:ide', 'traces'])
    expect(screensOf(state, 'b')).toEqual(['chat', 'traces'])
  })

  it('a second one joins the first as a tab', () => {
    let state = open(start(alone), 'a', 'ext:ide')
    const paneId = tabPaneIds(drawn(state, 'a'))[1]
    state = open(state, 'a', 'ext:browser')
    expect(screensOf(state, 'a')).toEqual(['chat', 'ext:browser'])
    const list = paneTabsOf(drawn(state, 'a'), paneId)
    expect(list.map((entry) => entry.screen)).toEqual([
      'ext:ide',
      'ext:browser',
    ])
    state = editTab(state, 'a', (tab) =>
      withPaneTabActivated(tab, paneId, list[0].id),
    )
    expect(screensOf(state, 'a')).toEqual(['chat', 'ext:ide'])
    expect(paneTabsOf(drawn(state, 'a'), paneId)).toEqual(list)
  })

  it('a page every chat shares is there for all of them', () => {
    const state = open(start(alone), 'a', 'ext:kanban')
    expect(screensOf(state, 'b')).toEqual(['chat', 'ext:kanban'])
    expect(state.chatPanels ?? {}).toEqual({})
  })
})

describe('an edit', () => {
  it('that changes nothing keeps the stored document as it was', () => {
    const state = open(start(withTraces), 'a', 'ext:ide')
    const same = edit(state, 'a', (value) => value)
    expect(same.tabs[0]).toBe(state.tabs[0])
    expect(same.chatPanels).toEqual(state.chatPanels)
  })

  it('keeps widths, and the shared columns keep their own', () => {
    let state = open(start(alone), 'a', 'ext:ide')
    state = editTab(state, 'a', (tab) => withTabSizes(tab, [30, 70]))
    expect(tabSizes(drawn(state, 'a'))[1]).toBeCloseTo(0.7)
    expect(tabSizes(drawn(state, 'b'))).toEqual([1])
    // Another chat's edit in between leaves them alone.
    state = open(state, 'b', 'ext:browser')
    expect(tabSizes(drawn(state, 'a'))[1]).toBeCloseTo(0.7)
  })

  it('keeps the side a panel was dragged to', () => {
    let state = open(start(alone), 'a', 'ext:ide')
    const paneId = tabPaneIds(drawn(state, 'a'))[1]
    state = editTab(state, 'a', (tab) => withPaneMoved(tab, paneId, 'p-chat'))
    expect(screensOf(state, 'a')).toEqual(['ext:ide', 'chat'])
  })

  it('that closes a panel forgets it for that chat only', () => {
    let state = open(start(alone), 'a', 'ext:ide')
    state = open(state, 'b', 'ext:ide')
    const paneId = tabPaneIds(drawn(state, 'a'))[1]
    state = editTab(state, 'a', (tab) => withPaneRemoved(tab, paneId))
    expect(screensOf(state, 'a')).toEqual(['chat'])
    expect(screensOf(state, 'b')).toEqual(['chat', 'ext:ide'])
    expect(Object.keys(state.chatPanels ?? {})).toEqual(['b'])
  })

  it('that closes the chat column keeps its panels for the chat', () => {
    let state = open(start(withTraces), 'a', 'ext:ide')
    state = editTab(state, 'a', (tab) => withPaneRemoved(tab, 'p-chat'))
    expect(state.tabs[0].screens).toEqual(['traces'])
    expect(state.chatPanels?.a.panels).toHaveLength(1)
  })

  it('that leaves only a panel keeps it as the tab’s own', () => {
    let state = open(start(alone), 'a', 'ext:ide')
    const paneId = tabPaneIds(drawn(state, 'a'))[1]
    state = editTab(state, 'a', (tab) => withOnlyPane(tab, paneId))
    expect(state.tabs[0].screens).toEqual(['ext:ide'])
    expect(state.tabs[0].paneIds).toEqual([paneId])
    expect(state.chatPanels).toEqual({})
  })

  it('gives every width a divider can reach, and draws that one', () => {
    let state = open(start(alone), 'a', 'ext:ide')
    for (const size of [0.85, 0.88]) {
      state = editTab(state, 'a', (tab) => withTabSizes(tab, [1 - size, size]))
      expect(tabSizes(drawn(state, 'a'))[1]).toBeCloseTo(size)
    }
    // Repeating it moves nothing and writes nothing.
    const again = editTab(state, 'a', (tab) => ({ ...tab }))
    expect(again.chatPanels).toBe(state.chatPanels)
    expect(again.tabs[0].sizes).toEqual(state.tabs[0].sizes)
  })

  it('reaches that width beside a narrow shared column too', () => {
    let state = open(start(withTraces), 'a', 'ext:ide')
    state = editTab(state, 'a', (tab) => withTabSizes(tab, [0.12, 0.82, 0.06]))
    expect(tabSizes(drawn(state, 'a'))[1]).toBeCloseTo(0.82)
  })

  it('of the tab never costs a chat its own copy of a page every chat has', () => {
    let state = open(start(withTraces), 'a', 'ext:ide')
    // What an older worker's `open` writes: the page as a shared column.
    state = {
      ...state,
      tabs: [
        {
          ...state.tabs[0],
          columns: 3,
          screens: ['chat', 'ext:ide', 'traces'],
          paneIds: ['p-chat', 'p-worker', 'p-side'],
          sizes: undefined,
        },
      ],
    }
    state = editTab(state, 'a', (tab) => ({ ...tab, name: 'x' }))
    expect(state.tabs[0].screens).toEqual(['chat', 'ext:ide', 'traces'])
    expect(state.chatPanels?.a.panels).toHaveLength(1)
    expect(columnForChat(drawn(state, 'a'), 'ext:ide', 'a')).toBe(1)
  })
})

describe('one width for every chat', () => {
  const at = (state: WorkspaceState, chatId: string, share: number) =>
    projectTab(
      state.tabs[0],
      state.chatPanels ?? {},
      showing(chatId).home,
      share,
    )

  it('is drawn instead of a chat’s own, which stays stored', () => {
    let state = open(start(withTraces), 'a', 'ext:ide')
    state = editTab(state, 'a', (tab) => withTabSizes(tab, [30, 40, 30]))
    state = open(state, 'b', 'ext:browser')
    for (const chatId of ['a', 'b']) {
      const sizes = tabSizes(at(state, chatId, 0.6))
      expect(sizes[1]).toBeCloseTo(0.6)
      expect(sizes.reduce((sum, size) => sum + size, 0)).toBeCloseTo(1)
    }
    expect(tabSizes(drawn(state, 'a'))[1]).toBeCloseTo(0.4)
  })

  it('leaves the other columns their least width, also one from a tab with fewer', () => {
    let state = open(start(withTraces), 'a', 'ext:ide')
    state = editTab(state, 'a', (tab) => withTabSizes(tab, [1, 1, 1]))
    // 0.88 is the widest beside a chat alone.
    for (const share of [0.88, 0.95]) {
      expect(tabSizes(at(state, 'a', share))).toEqual([
        expect.closeTo(0.12),
        expect.closeTo(0.76),
        expect.closeTo(0.12),
      ])
    }
  })

  it('lifts a narrow column to the least width, at the wide one’s cost', () => {
    const tab = { ...withTraces, sizes: [0.3, 0.7] }
    const state = open(start(tab), 'a', 'ext:ide')
    // The chat would get 0.09.
    expect(tabSizes(at(state, 'a', 0.7))).toEqual([
      expect.closeTo(0.12),
      expect.closeTo(0.7),
      expect.closeTo(0.18),
    ])
    // Off, they split what is left as they are stored.
    const [chat, panel, traces] = tabSizes(drawn(state, 'a'))
    expect(chat / (1 - panel)).toBeCloseTo(0.3)
    expect(traces / (1 - panel)).toBeCloseTo(0.7)
  })

  it('an edit that leaves the tab’s own columns alone doesn’t store them lifted', () => {
    const tab = { ...withTraces, sizes: [0.3, 0.7] }
    const state: WorkspaceState = {
      ...start(tab),
      chatPanels: {
        a: {
          at: 1,
          panels: [
            { id: 'one', screen: 'ext:ide', size: 0.2, side: 'right' },
            { id: 'two', screen: 'ext:browser', size: 0.2, side: 'right' },
          ],
        },
      },
    }
    const next = inChatView(
      (view) => ({
        ...view,
        tabs: view.tabs.map((one) =>
          withTabSizes(one, [0.12, 0.25, 0.45, 0.18]),
        ),
      }),
      { shown: showing('a'), asking: 'a', isShared, share: 0.7 },
    )(state)
    expect(tabSizes(next.tabs[0])).toEqual([0.3, 0.7])
    expect(tabSizes(at(next, 'a', 0.7))).toEqual(
      [0.12, 0.25, 0.45, 0.18].map((size) => expect.closeTo(size)),
    )
  })

  it('has room for each of a chat’s panels, also one from a chat with fewer', () => {
    const panels: ChatPanels = {
      a: {
        at: 1,
        panels: [
          { id: 'one', screen: 'ext:ide', size: 0.1, side: 'right' },
          { id: 'two', screen: 'ext:browser', size: 0.5, side: 'right' },
        ],
      },
    }
    // The least width for each.
    expect(
      tabSizes(projectTab(alone, panels, showing('a').home, 0.12)),
    ).toEqual([
      expect.closeTo(0.76),
      expect.closeTo(0.12),
      expect.closeTo(0.12),
    ])
  })

  it('splits between two panels of a chat as they are stored', () => {
    const panels: ChatPanels = {
      a: {
        at: 1,
        panels: [
          { id: 'left', screen: 'ext:ide', size: 0.1, side: 'left' },
          { id: 'right', screen: 'ext:browser', size: 0.3, side: 'right' },
        ],
      },
    }
    const sizes = tabSizes(projectTab(alone, panels, showing('a').home, 0.6))
    expect(sizes).toEqual([
      expect.closeTo(0.15),
      expect.closeTo(0.4),
      expect.closeTo(0.45),
    ])
  })
})

describe('Show in every chat', () => {
  it('gives a pane to all, and back to one, under the same id', () => {
    const opened = open(start(alone), 'a', 'ext:ide')
    const paneId = tabPaneIds(drawn(opened, 'a'))[1]
    const pinned = editTab(opened, 'a', (tab) =>
      withPaneChat(tab, paneId, null),
    )
    expect(screensOf(pinned, 'b')).toEqual(['chat', 'ext:ide'])
    expect(tabPaneIds(drawn(pinned, 'b'))[1]).toBe(paneId)
    expect(pinned.chatPanels).toEqual({})

    const back = editTab(pinned, 'b', (tab) => withPaneChat(tab, paneId, 'b'))
    expect(screensOf(back, 'a')).toEqual(['chat'])
    expect(tabPaneIds(drawn(back, 'b'))[1]).toBe(paneId)
  })
})

describe('two chats side by side', () => {
  const shown: ShownChats = {
    home: [
      { paneId: 'p-a', chatId: 'a' },
      { paneId: 'p-b', chatId: 'b' },
    ],
  }
  const panel = (id: string): ChatPanels[string] => ({
    at: 1,
    panels: [{ id, screen: 'ext:ide', size: 0.25, side: 'right' }],
  })
  const tab: WorkspaceTab = {
    id: 'home',
    columns: 2,
    screens: ['chat', 'chat:b'],
    paneIds: ['p-a', 'p-b'],
  }

  it('each have their own copy of a page beside them', () => {
    const both = projectTab(
      tab,
      { a: panel('ide-a'), b: panel('ide-b') },
      shown.home,
    )
    expect(tabPaneIds(both)).toEqual(['p-a', 'ide-a', 'p-b', 'ide-b'])
    expect(both.paneChats).toEqual({ 'ide-a': 'a', 'ide-b': 'b' })
    expect(columnForChat(both, 'ext:ide', 'a')).toBe(1)
    expect(columnForChat(both, 'ext:ide', 'b')).toBe(3)
    expect(columnForChat(both, 'ext:ide', 'c')).toBe(-1)
    expect(tabSizes(both).reduce((sum, size) => sum + size, 0)).toBeCloseTo(1)
  })

  it('keep their own widths where every other chat has one width', () => {
    const all = { a: panel('ide-a'), b: panel('ide-b') }
    expect(projectTab(tab, all, shown.home, 0.6)).toEqual(
      projectTab(tab, all, shown.home),
    )
  })

  it('never squeeze the chats below the least width of a column', () => {
    const wide = (id: string) => ({
      at: 1,
      panels: [{ ...panel(id).panels[0], size: 0.5 }],
    })
    const both = projectTab(
      tab,
      { a: wide('ide-a'), b: wide('ide-b') },
      shown.home,
    )
    const [a, ideA, b, ideB] = tabSizes(both)
    expect([a, b]).toEqual([expect.closeTo(0.12), expect.closeTo(0.12)])
    expect([ideA, ideB]).toEqual([expect.closeTo(0.38), expect.closeTo(0.38)])
  })

  it('one can open a page the other already has', () => {
    const one = projectTab(tab, { a: panel('ide-a') }, shown.home)
    const split = (forChat: string) =>
      withPaneSplit(one, 'p-b', 'right', 'ext:ide', () => 'ide-b', forChat)
    expect(split('a')).toBe(one)
    expect(tabPaneIds(split('b'))).toEqual(['p-a', 'ide-a', 'p-b', 'ide-b'])
  })
})

describe('one chat in two workspace tabs', () => {
  const two: WorkspaceState = {
    tabs: [
      { ...withTraces, id: 'one' },
      { id: 'two', columns: 1, screens: ['chat:a'], paneIds: ['p-two'] },
    ],
    activeTabId: 'one',
    chatPanels: {
      a: {
        at: 1,
        panels: [
          {
            id: 'ide-a',
            screen: 'ext:ide',
            size: 0.4,
            side: 'right',
            after: 'p-side',
          },
        ],
      },
    },
  }
  const rules = {
    shown: {
      one: [{ paneId: 'p-chat', chatId: 'a' }],
      two: [{ paneId: 'p-two', chatId: 'a' }],
    },
    asking: 'a',
    isShared,
  }
  const editing = (id: string, update: (tab: WorkspaceTab) => WorkspaceTab) =>
    inChatView(
      (state) => ({
        ...state,
        tabs: state.tabs.map((tab) => (tab.id === id ? update(tab) : tab)),
      }),
      rules,
    )(two)

  it('a width set in one keeps the place it has in the other', () => {
    const next = editing('two', (tab) => withTabSizes(tab, [0.3, 0.7]))
    expect(next.chatPanels?.a.panels[0]).toMatchObject({
      size: 0.7,
      after: 'p-side',
    })
  })

  it('closing its column in one leaves the panel to the other', () => {
    const next = editing('one', (tab) => withPaneRemoved(tab, 'p-chat'))
    expect(next.chatPanels).toBe(two.chatPanels)
  })
})

describe('the stored panels', () => {
  it('are read defensively, and keep what a newer console added', () => {
    expect(parseChatPanels({ chatPanels: 'no' })).toEqual({})
    expect(
      parseChatPanels({
        chatPanels: {
          a: {
            at: 7,
            panels: [
              {
                id: 'p',
                screen: 'ext:ide',
                size: -1,
                newer: true,
                tabs: [null],
              },
              { id: '', screen: 'ext:ide' },
              { id: 'q', screen: 'chat' },
              null,
            ],
          },
          b: 'no',
          c: { at: 1, panels: [] },
        },
      }),
    ).toEqual({
      a: {
        at: 7,
        panels: [
          { id: 'p', screen: 'ext:ide', size: 0.5, side: 'right', newer: true },
        ],
      },
    })
  })

  it('let the longest unchanged chat go, however the store sorts them', () => {
    let all: ChatPanels = {}
    const ids = Array.from(
      { length: MAX_CHATS_WITH_PANELS + 1 },
      // The newest sorts first.
      (_, i) => `chat-${String(500 - i)}`,
    )
    ids.forEach((id, i) => {
      const panel = { id: `p-${i}`, screen: 'ext:ide', size: 0.5 } as const
      all = withPanelsOf(all, id, [{ ...panel, side: 'right' }], () => i)
      all = Object.fromEntries(
        Object.entries(all).sort(([a], [b]) => a.localeCompare(b)),
      )
    })
    expect(Object.keys(all)).toHaveLength(MAX_CHATS_WITH_PANELS)
    expect(all[ids[0]]).toBeUndefined()
    expect(all[ids[ids.length - 1]]).toBeDefined()
  })

  it('take a page for a chat that is not on screen, and give it up', () => {
    let all = withPanelOpened({}, 'c', 'ext:ide', 'p1')
    all = withPanelOpened(all, 'c', 'ext:browser', 'p2')
    expect(all.c.panels).toEqual([
      expect.objectContaining({
        id: 'p1',
        screen: 'ext:browser',
        tabs: [
          { id: 'p1', screen: 'ext:ide' },
          { id: 'p2', screen: 'ext:browser' },
        ],
      }),
    ])
    expect(withPanelOpened(all, 'c', 'ext:ide', 'p3').c.panels[0].screen).toBe(
      'ext:ide',
    )
    expect(withoutPanel(all, 'p1')).toEqual({})
  })
})
