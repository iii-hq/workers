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
import { inChatView, projectTab, withPanelClosed } from './chat-panels-view'
import { type ClosedPages, pagesElsewhere, withPageBack } from './closed-pages'
import {
  paneTabsOf,
  withPaneTabActivated,
  withPaneTabClosed,
  withScreenInPaneTabs,
} from './pane-tabs'
import type { SessionLink } from './session-parents'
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
    // Closed where only one of its tabs was on screen, the other one stays.
    const two = withPanelsOf({}, 'a', [
      {
        id: 'p1',
        screen: 'ext:browser',
        size: 0.5,
        side: 'right',
        tabs: [
          { id: 'p1', screen: 'ext:browser' },
          { id: 't2', screen: 'ext:ide' },
        ],
      },
    ])
    expect(withoutPanel(two, 'p1', ['p1']).a.panels).toMatchObject([
      { id: 't2', screen: 'ext:ide', tabs: [{ id: 't2' }] },
    ])
    expect(withoutPanel(two, 'p1', ['p1', 't2'])).toEqual({})
  })
})

describe('the panels of a chat’s sub-agents and side chats', () => {
  // Started in this order, which their ids don't have.
  const links: Record<string, SessionLink> = {
    sub: { parent: 'root', since: 1 },
    deep: { parent: 'sub', since: 2 },
  }
  const partOf = (id: string) => links[id]
  const ide = (id: string): ChatPanels[string] => ({
    at: 1,
    panels: [{ id, screen: 'ext:ide', size: 0.25, side: 'right' }],
  })
  const browser = (id: string): ChatPanels[string] => ({
    at: 1,
    panels: [{ id, screen: 'ext:browser', size: 0.25, side: 'right' }],
  })
  const beside = (all: ChatPanels, chatId = 'root', closed: ClosedPages = {}) =>
    projectTab(alone, all, showing(chatId).home, partOf, undefined, closed)
  const onRoot = (...pages: string[]) => ({
    root: { at: expect.any(Number), pages },
  })
  const besideRoot = (id: string) => (id in links ? 'root' : undefined)
  const besideAfter = (state: WorkspaceState, chatId = 'root') =>
    tabPaneIds(beside(state.chatPanels ?? {}, chatId, state.closedPages))
  const editBeside = (
    chatPanels: ChatPanels,
    update: (tab: WorkspaceTab) => WorkspaceTab,
  ) =>
    inChatView((state) => ({ ...state, tabs: state.tabs.map(update) }), {
      shown: showing('root'),
      asking: 'root',
      isShared,
      partOf,
    })({ ...start(alone), chatPanels })

  it('stand beside it as theirs, and beside themselves alone', () => {
    const all = { root: browser('b-root'), sub: ide('i-sub') }
    expect(tabPaneIds(beside(all))).toEqual(['p-chat', 'b-root', 'i-sub'])
    expect(beside(all).paneChats).toEqual({ 'b-root': 'root', 'i-sub': 'sub' })
    expect(tabPaneIds(beside(all, 'sub'))).toEqual(['p-chat', 'i-sub'])
    expect(beside(all, 'other')).toBe(alone)
  })

  it('leave out a page that already stands there', () => {
    const all = { root: ide('i-root'), sub: ide('i-sub'), deep: ide('i-deep') }
    expect(tabPaneIds(beside(all))).toEqual(['p-chat', 'i-root'])
    const { root: _root, ...theirs } = all
    expect(tabPaneIds(beside(theirs))).toEqual(['p-chat', 'i-sub'])
    // Left out is not closed.
    const closed = editBeside(all, (tab) => withPaneRemoved(tab, 'i-root'))
    expect(Object.keys(closed.chatPanels ?? {})).toEqual(['sub', 'deep'])
    // And the next one's doesn't come up in its place.
    expect(closed.closedPages).toEqual(onRoot('ext:ide'))
    expect(besideAfter(closed)).toEqual(['p-chat'])
  })

  it('stand beside the nearest chat on screen, once', () => {
    const tab: WorkspaceTab = {
      id: 'home',
      columns: 2,
      screens: ['chat', 'chat:sub'],
      paneIds: ['p-root', 'p-sub'],
    }
    const both = projectTab(
      tab,
      { deep: ide('i-deep') },
      [
        { paneId: 'p-root', chatId: 'root' },
        { paneId: 'p-sub', chatId: 'sub' },
      ],
      partOf,
    )
    expect(tabPaneIds(both)).toEqual(['p-root', 'p-sub', 'i-deep'])
  })

  it('keep what is changed there: the width, and the tab in front', () => {
    const wide = editBeside({ sub: ide('i-sub') }, (tab) =>
      withTabSizes(tab, [0.4, 0.6]),
    )
    expect(wide.chatPanels?.sub.panels[0].size).toBeCloseTo(0.6)
    const front = editBeside({ sub: ide('i-sub') }, (tab) => ({
      ...tab,
      screens: ['chat', 'ext:browser'],
    }))
    expect(front.chatPanels?.sub.panels[0].screen).toBe('ext:browser')
  })

  it('keep a page left out there when the rest is closed or given away', () => {
    const tabs = [
      { id: 'i-sub', screen: 'ext:ide' as const },
      { id: 't-web', screen: 'ext:browser' as const },
    ]
    const sub = { at: 1, panels: [{ ...ide('i-sub').panels[0], tabs }] }
    const all = { root: ide('i-root'), sub }
    expect(beside(all).screens).toEqual(['chat', 'ext:ide', 'ext:browser'])
    const closed = editBeside(all, (tab) => withPaneRemoved(tab, 'i-sub'))
    expect(closed.chatPanels?.sub.panels).toMatchObject([
      { id: 'i-sub', screen: 'ext:ide' },
    ])
    const shared = editBeside(all, (tab) => withPaneChat(tab, 'i-sub', null))
    expect(shared.tabs[0].screens).toContain('ext:browser')
    const [kept] = shared.chatPanels?.sub.panels ?? []
    expect(kept.screen).toBe('ext:ide')
    // The pane went with the page that was given away.
    expect(tabPaneIds(shared.tabs[0])).not.toContain(kept.id)
  })

  it('keep all their tabs when a tab of another pane is clicked', () => {
    const tabs = [
      { id: 'i-sub', screen: 'ext:ide' as const },
      { id: 't-web', screen: 'ext:browser' as const },
    ]
    const sub = { at: 1, panels: [{ ...ide('i-sub').panels[0], tabs }] }
    const shared: WorkspaceTab = {
      ...withTraces,
      paneTabs: {
        'p-side': [
          { id: 'p-side', screen: 'traces' },
          { id: 't-workers', screen: 'workers' },
        ],
      },
    }
    const next = inChatView(
      (state) => ({
        ...state,
        tabs: state.tabs.map((tab) =>
          withPaneTabActivated(tab, 'p-side', 't-workers'),
        ),
      }),
      { shown: showing('root'), asking: 'root', isShared, partOf },
    )({ ...start(shared), chatPanels: { root: browser('b-root'), sub } })
    expect(next.tabs[0].screens).toEqual(['chat', 'workers'])
    expect(next.chatPanels?.sub.panels[0]).toMatchObject({
      screen: 'ext:ide',
      tabs,
    })
  })

  it('are named in the order they stand, also when started at the same time', () => {
    const all = { z: ide('i-z'), a: ide('i-a') }
    const twins = (id: string) =>
      id === 'z' || id === 'a' ? { parent: 'root', since: 5 } : undefined
    const closed = { root: { at: 1, pages: ['ext:ide' as const] } }
    const beside = (id: string) => twins(id)?.parent
    expect(pagesElsewhere('root', closed, all, beside, twins)).toEqual([
      { page: 'ext:ide', owner: 'a' },
    ])
    const drawn = projectTab(alone, all, showing('root').home, twins)
    expect(tabPaneIds(drawn)).toEqual(['p-chat', 'i-a'])
  })

  it('leave a tab that is full as it is, and stay with their chat', () => {
    const paneIds = ['p-chat', ...Array.from({ length: 63 }, (_, i) => `p${i}`)]
    const full: WorkspaceTab = {
      id: 'home',
      columns: 64,
      screens: ['chat', ...paneIds.slice(1).map((id) => `ext:${id}` as const)],
      paneIds,
    }
    const state = { ...start(full), chatPanels: { root: ide('i-root') } }
    const seen = projectTab(full, state.chatPanels, showing('root').home)
    expect(tabPaneIds(seen)).toEqual(paneIds)
    const after = inChatView(
      (now) => ({
        ...now,
        tabs: now.tabs.map((t) => withPaneRemoved(t, 'p0')),
      }),
      { shown: showing('root'), asking: 'root', isShared },
    )(state)
    expect(after.chatPanels).toEqual(state.chatPanels)
  })

  it('don’t change places when one of them is changed', () => {
    const wide = editBeside({ sub: ide('i-sub'), deep: ide('i-deep') }, (tab) =>
      withTabSizes(tab, [0.4, 0.6]),
    )
    // Stored, the one just changed is the last.
    expect(Object.keys(wide.chatPanels ?? {})).toEqual(['deep', 'sub'])
    const now = projectTab(
      alone,
      wide.chatPanels ?? {},
      showing('root').home,
      partOf,
    )
    expect(tabPaneIds(now)).toEqual(['p-chat', 'i-sub'])
    expect(tabSizes(now)[1]).toBeCloseTo(0.6)
  })

  it('stay with the one they belong to when they are closed beside another', () => {
    const all = { root: browser('b-root'), sub: ide('i-sub') }
    const closed = editBeside(all, (tab) => withPaneRemoved(tab, 'i-sub'))
    expect(closed.chatPanels?.sub).toEqual(all.sub)
    expect(besideAfter(closed)).toEqual(['p-chat', 'b-root'])
    expect(besideAfter(closed, 'sub')).toEqual(['p-chat', 'i-sub'])
    // The chat says who has it, and brings it back.
    const said = pagesElsewhere(
      'root',
      closed.closedPages ?? {},
      closed.chatPanels ?? {},
      besideRoot,
      partOf,
    )
    expect(said).toEqual([{ page: 'ext:ide', owner: 'sub' }])
    const back = withPageBack(closed.closedPages ?? {}, 'root', 'ext:ide')
    expect(back).toEqual({})
    expect(besideAfter({ ...closed, closedPages: back })).toEqual([
      'p-chat',
      'b-root',
      'i-sub',
    ])
  })

  it('keep a tab that is closed beside another, in its place', () => {
    const tabs = [
      { id: 'i-sub', screen: 'ext:ide' as const },
      { id: 't-web', screen: 'ext:browser' as const },
    ]
    const sub = { at: 1, panels: [{ ...ide('i-sub').panels[0], tabs }] }
    const closed = editBeside(
      { sub },
      (tab) => withPaneTabClosed(tab, 'i-sub', 'i-sub') ?? tab,
    )
    expect(closed.closedPages).toEqual(onRoot('ext:ide'))
    expect(closed.chatPanels?.sub.panels[0].tabs).toEqual(tabs)
    const now = beside(closed.chatPanels ?? {}, 'root', closed.closedPages)
    expect(now.screens).toEqual(['chat', 'ext:browser'])
  })

  it('are closed beside one of two chats, whatever stands beside the other', () => {
    const tab: WorkspaceTab = {
      id: 'home',
      columns: 2,
      screens: ['chat', 'chat:other'],
      paneIds: ['p-root', 'p-other'],
    }
    const shown = {
      home: [
        { paneId: 'p-root', chatId: 'root' },
        { paneId: 'p-other', chatId: 'other' },
      ],
    }
    const close = (chatPanels: ChatPanels, paneId: string) =>
      inChatView(
        (state) => ({
          ...state,
          tabs: state.tabs.map((one) => withPaneRemoved(one, paneId)),
        }),
        { shown, asking: 'root', isShared, partOf },
      )({ ...start(tab), chatPanels })
    const draw = (state: WorkspaceState) =>
      tabPaneIds(
        projectTab(
          tab,
          state.chatPanels ?? {},
          shown.home,
          partOf,
          undefined,
          state.closedPages,
        ),
      )
    const theirs = close({ sub: ide('i-sub'), other: ide('i-other') }, 'i-sub')
    expect(theirs.closedPages).toEqual(onRoot('ext:ide'))
    expect(draw(theirs)).toEqual(['p-root', 'p-other', 'i-other'])
    const own = close(
      { root: ide('i-root'), sub: ide('i-sub'), other: ide('i-other') },
      'i-root',
    )
    expect(draw(own)).toEqual(['p-root', 'p-other', 'i-other'])
  })

  it('can be closed when the same page is every chat’s, too', () => {
    const all = { root: ide('i-root'), sub: ide('i-sub') }
    const shared = editBeside(all, (tab) => withPaneChat(tab, 'i-root', null))
    const drawn = (state: WorkspaceState) =>
      projectTab(
        state.tabs[0],
        state.chatPanels ?? {},
        showing('root').home,
        partOf,
        undefined,
        state.closedPages,
      )
    expect(tabPaneIds(drawn(shared))).toContain('i-sub')
    const closed = inChatView(
      (state) => ({
        ...state,
        tabs: state.tabs.map((tab) => withPaneRemoved(tab, 'i-sub')),
      }),
      { shown: showing('root'), asking: 'root', isShared, partOf },
    )(shared)
    expect(tabPaneIds(drawn(closed))).not.toContain('i-sub')
    expect(Object.keys(closed.chatPanels ?? {})).toEqual(['sub'])
  })

  it('stay with theirs when their chat is left while the pane closes', () => {
    const state = {
      ...start(alone),
      chatPanels: { root: browser('b-root'), sub: ide('i-sub') },
    }
    const theirs = withPanelClosed(state, 'i-sub', ['i-sub'], 'root', partOf)
    expect(theirs.chatPanels).toEqual(state.chatPanels)
    expect(theirs.closedPages).toEqual(onRoot('ext:ide'))
    const own = withPanelClosed(state, 'b-root', undefined, 'root', partOf)
    expect(Object.keys(own.chatPanels ?? {})).toEqual(['sub'])
    expect(own.closedPages).toEqual({})
  })

  it('are closed for good where they belong', () => {
    const next = inChatView(
      (state) => ({
        ...state,
        tabs: state.tabs.map((tab) => withPaneRemoved(tab, 'i-sub')),
      }),
      { shown: showing('sub'), asking: 'sub', isShared, partOf },
    )({ ...start(alone), chatPanels: { sub: ide('i-sub') } })
    expect(next.chatPanels).toEqual({})
    expect(next.closedPages).toEqual({})
  })

  it('are not closed by giving them to every chat, or by a page no part has', () => {
    const all = { root: browser('b-root'), sub: ide('i-sub') }
    const shared = editBeside(all, (tab) => withPaneChat(tab, 'i-sub', null))
    expect(shared.closedPages).toEqual({})
    const own = editBeside(all, (tab) => withPaneRemoved(tab, 'b-root'))
    expect(own.closedPages).toEqual({})
    expect(Object.keys(own.chatPanels ?? {})).toEqual(['sub'])
  })
})
