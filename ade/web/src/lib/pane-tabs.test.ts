import { describe, expect, it } from 'vitest'
import {
  findPaneTab,
  paneTabIds,
  paneTabsOf,
  resourcePaneFor,
  withPaneTabActivated,
  withPaneTabAdded,
  withPaneTabClosed,
  withPaneTabMoved,
  withScreenInPaneTabs,
} from './pane-tabs'
import { type WorkspaceTab, withPaneRemoved } from './workspace-tabs'

const home = (): WorkspaceTab => ({
  id: 'tab-home',
  columns: 2,
  screens: ['chat', 'traces'],
  paneIds: ['pane-chat', 'pane-side'],
})

let counter = 0
const ids = () => `view-${++counter}`

/** Open screens one after another, the way a chat asks for them. */
function openAll(tab: WorkspaceTab, ...screens: string[]): WorkspaceTab {
  let tabs = [tab]
  for (const screen of screens) {
    const next = withScreenInPaneTabs(tabs, tab.id, screen, {}, ids)
    if (!next) throw new Error(`${screen} did not open as a tab`)
    tabs = next.tabs
  }
  return tabs[0]
}

const screensOf = (tab: WorkspaceTab, paneId: string) =>
  paneTabsOf(tab, paneId).map((entry) => entry.screen)

describe('paneTabsOf', () => {
  it('is the one screen a pane shows when nothing is stored', () => {
    expect(paneTabsOf(home(), 'pane-side')).toEqual([
      { id: 'pane-side', screen: 'traces' },
    ])
  })

  it('is nothing for an empty pane or an unknown one', () => {
    const tab = { ...home(), screens: ['chat', null] }
    expect(paneTabsOf(tab, 'pane-side')).toEqual([])
    expect(paneTabsOf(home(), 'pane-gone')).toEqual([])
  })

  it('ignores a stored list that no longer holds the screen on show', () => {
    const tab: WorkspaceTab = {
      ...home(),
      // An older client swapped the pane to workers without the list.
      screens: ['chat', 'workers'],
      paneTabs: {
        'pane-side': [
          { id: 'pane-side', screen: 'traces' },
          { id: 'v', screen: 'ext:ide' },
        ],
      },
    }
    expect(paneTabsOf(tab, 'pane-side')).toEqual([
      { id: 'pane-side', screen: 'workers' },
    ])
  })

  it('drops a tab whose screen another column shows, and malformed lists', () => {
    const tab: WorkspaceTab = {
      ...home(),
      columns: 3,
      screens: ['chat', 'traces', 'ext:ide'],
      paneIds: ['pane-chat', 'pane-side', 'pane-ide'],
      paneTabs: {
        'pane-side': [
          { id: 'pane-side', screen: 'traces' },
          { id: 'v', screen: 'ext:ide' },
        ],
      },
    }
    expect(screensOf(tab, 'pane-side')).toEqual(['traces'])
    const broken = {
      ...home(),
      paneTabs: { 'pane-side': [{ id: 3 }] },
    } as unknown as WorkspaceTab
    expect(screensOf(broken, 'pane-side')).toEqual(['traces'])
  })
})

describe('withScreenInPaneTabs', () => {
  it('opens a page from the chat as a tab in the pane beside it', () => {
    const tab = openAll(home(), 'ext:ide')
    expect(tab.columns).toBe(2)
    expect(tab.screens).toEqual(['chat', 'ext:ide'])
    // The pane's first tab keeps the pane id: nothing it held remounts.
    expect(paneTabsOf(tab, 'pane-side')).toEqual([
      { id: 'pane-side', screen: 'traces' },
      { id: expect.any(String), screen: 'ext:ide' },
    ])
  })

  it('adds later pages at the end and never duplicates one', () => {
    const tab = openAll(home(), 'ext:ide', 'ext:browser', 'ext:ide')
    expect(screensOf(tab, 'pane-side')).toEqual([
      'traces',
      'ext:ide',
      'ext:browser',
    ])
    // The one already open came to the front instead.
    expect(tab.screens[1]).toBe('ext:ide')
  })

  it('brings a tab to the front in another workspace tab, and goes there', () => {
    const other = openAll(
      { ...home(), id: 'tab-other', paneIds: ['o-chat', 'o-side'] },
      'ext:ide',
      'ext:browser',
    )
    const here = home()
    const next = withScreenInPaneTabs(
      [here, other],
      here.id,
      'ext:ide',
      {},
      ids,
    )
    expect(next?.activeTabId).toBe('tab-other')
    expect(next?.tabs[1].screens[1]).toBe('ext:ide')
    expect(next?.tabs[0]).toBe(here)
  })

  it('leaves chats, special placements and screens on show to the columns', () => {
    const tabs = [home()]
    expect(withScreenInPaneTabs(tabs, 'tab-home', 'chat:s1')).toBeNull()
    expect(
      withScreenInPaneTabs(tabs, 'tab-home', 'ext:ide', { replaces: 'traces' }),
    ).toBeNull()
    expect(
      withScreenInPaneTabs(tabs, 'tab-home', 'ext:ide', { sizes: [1, 1, 1] }),
    ).toBeNull()
    expect(withScreenInPaneTabs(tabs, 'tab-home', 'traces')).toBeNull()
  })

  it('splits as before when no page sits beside the chat', () => {
    const lone: WorkspaceTab = { id: 't', columns: 1, screens: ['chat'] }
    expect(withScreenInPaneTabs([lone], 't', 'ext:ide')).toBeNull()
    const chats: WorkspaceTab = {
      id: 't',
      columns: 2,
      screens: ['chat', 'chat:s2'],
    }
    expect(withScreenInPaneTabs([chats], 't', 'ext:ide')).toBeNull()
  })
})

describe('resourcePaneFor', () => {
  it('reads the side the caller asked for, beside the screen it named', () => {
    const tab: WorkspaceTab = {
      id: 't',
      columns: 3,
      screens: ['workers', 'chat', 'traces'],
      paneIds: ['a', 'b', 'c'],
    }
    expect(resourcePaneFor(tab)).toBe('c')
    expect(resourcePaneFor(tab, 'chat', 'left')).toBe('a')
    expect(resourcePaneFor(tab, 'traces', 'right')).toBeNull()
  })
})

describe('closing a pane tab', () => {
  const three = () => openAll(home(), 'ext:ide', 'ext:browser')
  const idOf = (tab: WorkspaceTab, screen: string) =>
    findPaneTab(tab, screen)?.entry.id ?? ''

  it('brings up the tab to the right of the one closed', () => {
    let tab = three()
    tab = withPaneTabActivated(tab, 'pane-side', idOf(tab, 'ext:ide'))
    const next = withPaneTabClosed(tab, 'pane-side', idOf(tab, 'ext:ide'))
    expect(next?.screens[1]).toBe('ext:browser')
    expect(next && screensOf(next, 'pane-side')).toEqual([
      'traces',
      'ext:browser',
    ])
  })

  it('brings up the one to the left when the last tab closes', () => {
    const tab = three()
    const next = withPaneTabClosed(tab, 'pane-side', idOf(tab, 'ext:browser'))
    expect(next?.screens[1]).toBe('ext:ide')
  })

  it('keeps the tab on show when a tab behind it closes', () => {
    const tab = three()
    const next = withPaneTabClosed(tab, 'pane-side', 'pane-side')
    expect(next?.screens[1]).toBe('ext:browser')
    expect(next && screensOf(next, 'pane-side')).toEqual([
      'ext:ide',
      'ext:browser',
    ])
  })

  it('keeps the last tab under its own id, and leaves closing it to the pane', () => {
    const two = openAll(home(), 'ext:ide')
    const one = withPaneTabClosed(two, 'pane-side', 'pane-side')
    expect(one?.screens).toEqual(['chat', 'ext:ide'])
    // Under the pane's id its page would start again, without its state.
    expect(one && paneTabIds(one)).toEqual(['pane-chat', paneTabIds(two)[2]])
    expect(
      one && withPaneTabClosed(one, 'pane-side', paneTabIds(one)[1]),
    ).toBeNull()
  })
})

describe('moving and pruning', () => {
  it('reorders a pane tab without changing what is on show', () => {
    const tab = openAll(home(), 'ext:ide', 'ext:browser')
    const moved = withPaneTabMoved(tab, 'pane-side', 2, 0)
    expect(screensOf(moved, 'pane-side')).toEqual([
      'ext:browser',
      'traces',
      'ext:ide',
    ])
    expect(moved.screens[1]).toBe('ext:browser')
    expect(withPaneTabMoved(tab, 'pane-side', 0, 9)).toBe(tab)
  })

  it('drops a removed pane’s tabs on the next edit', () => {
    const tab = openAll(
      {
        ...home(),
        columns: 3,
        screens: ['chat', 'traces', 'workers'],
        paneIds: ['pane-chat', 'pane-side', 'pane-w'],
      },
      'ext:ide',
    )
    const removed = withPaneRemoved(tab, 'pane-side')
    expect(paneTabIds(removed)).toEqual(['pane-chat', 'pane-w'])
    const added = withPaneTabAdded(removed, 'pane-w', 'ext:browser', ids)
    expect(Object.keys(added.paneTabs ?? {})).toEqual(['pane-w'])
  })

  it('lists every tab id for unsaved-work keys', () => {
    const tab = openAll(home(), 'ext:ide')
    expect(paneTabIds(tab)).toEqual([
      'pane-chat',
      'pane-side',
      expect.any(String),
    ])
  })
})
