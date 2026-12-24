/**
 * Browser-style tabs inside one workspace pane.
 *
 * A pane (one column of a workspace tab) shows one screen at a time, and
 * may keep others open behind it as tabs: a file, a page or a resource
 * opened from a chat lands as a tab in the pane beside that chat instead of
 * splitting off yet another column. `screens[column]` stays the pane's
 * active screen, so every column-level edit (and the ADE worker, which
 * mirrors those) keeps working unchanged; the tab list rides alongside,
 * keyed by stable pane id, so splitting, moving or removing columns never
 * has to carry it.
 *
 * A stored list is trusted only while it still holds the pane's active
 * screen. An edit made without it (an older client, the worker, a swap)
 * simply falls back to the one tab the pane shows. Each tab has its own id:
 * the pane's first tab reuses the pane id, so state a page keeps per pane
 * (unsaved work, editor memory) survives the pane growing a second tab.
 */

import { moveItem } from '@/lib/reorder'
import {
  anchorColumn,
  CHAT_SCREEN,
  isChatScreen,
  isValidScreen,
  newPaneId,
  type OpenDirection,
  type ScreenPlacement,
  type TabScreen,
  tabColumns,
  tabPaneIds,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'

/** One tab in a pane: a stable identity and the screen it shows. */
export interface PaneTab {
  id: string
  screen: TabScreen
}

/** The pane tabs of a workspace tab, by pane id (`WorkspaceTab.paneTabs`). */
export type PaneTabsByPane = Record<string, PaneTab[]>

/** The stored lists, read defensively: the layout is shared JSON. */
function storedPaneTabs(tab: WorkspaceTab): PaneTabsByPane {
  const raw: unknown = tab.paneTabs
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {}
  return raw as PaneTabsByPane
}

export function isPaneTab(value: unknown): value is PaneTab {
  if (!value || typeof value !== 'object') return false
  const tab = value as PaneTab
  return (
    typeof tab.id === 'string' && tab.id.length > 0 && isValidScreen(tab.screen)
  )
}

function columnScreens(tab: WorkspaceTab): (TabScreen | null)[] {
  return Array.from(
    { length: tabColumns(tab) },
    (_, i) => tab.screens[i] ?? null,
  )
}

/**
 * The tabs a pane shows, in order. Always holds the pane's active screen
 * (none for an empty pane). A tab whose screen another column shows is
 * dropped: a screen lives in one place per workspace tab.
 */
export function paneTabsOf(tab: WorkspaceTab, paneId: string): PaneTab[] {
  const paneIds = tabPaneIds(tab)
  const column = paneIds.indexOf(paneId)
  if (column < 0) return []
  const screens = columnScreens(tab)
  const active = screens[column]
  if (active === null) return []
  const fallback = [{ id: paneId, screen: active }]
  const stored = storedPaneTabs(tab)[paneId]
  if (!Array.isArray(stored) || !stored.every(isPaneTab)) return fallback
  // Two chats side by side may each have the same page open: only panes of
  // the same chat (or two shared ones) are one place.
  const chat = tab.paneChats?.[paneId]
  const elsewhere = new Set(
    screens.filter(
      (screen, index) =>
        index !== column &&
        screen !== null &&
        tab.paneChats?.[paneIds[index]] === chat,
    ),
  )
  const seenIds = new Set<string>()
  const seenScreens = new Set<string>()
  const kept = stored.filter((entry) => {
    if (seenIds.has(entry.id) || seenScreens.has(entry.screen)) return false
    if (entry.screen !== active && elsewhere.has(entry.screen)) return false
    seenIds.add(entry.id)
    seenScreens.add(entry.screen)
    return true
  })
  return kept.some((entry) => entry.screen === active) ? kept : fallback
}

/** Every pane tab id of a workspace tab (unsaved-work keys live on these). */
export function paneTabIds(tab: WorkspaceTab): string[] {
  return tabPaneIds(tab).flatMap((paneId) =>
    paneTabsOf(tab, paneId).map((entry) => entry.id),
  )
}

/** The pane (and its tab) that holds `screen`, active or behind. */
export function findPaneTab(
  tab: WorkspaceTab,
  screen: TabScreen,
): { paneId: string; column: number; entry: PaneTab } | null {
  const paneIds = tabPaneIds(tab)
  for (let column = 0; column < paneIds.length; column++) {
    const entry = paneTabsOf(tab, paneIds[column]).find(
      (candidate) => candidate.screen === screen,
    )
    if (entry) return { paneId: paneIds[column], column, entry }
  }
  return null
}

/** Write `lists` back, dropping panes that are gone or hold a single tab. */
function withPaneTabLists(
  tab: WorkspaceTab,
  lists: PaneTabsByPane,
): WorkspaceTab {
  const live = new Set(tabPaneIds(tab))
  const kept: PaneTabsByPane = {}
  for (const [paneId, list] of Object.entries(lists)) {
    // One tab is what a pane shows anyway: nothing to remember, unless it is
    // not the pane's first. Its id is what its page keeps its state under.
    if (live.has(paneId) && (list.length > 1 || list[0]?.id !== paneId))
      kept[paneId] = list
  }
  const { paneTabs: _previous, ...rest } = tab
  return Object.keys(kept).length > 0 ? { ...rest, paneTabs: kept } : rest
}

/** The normalized lists of every pane that has more than its first tab. */
function normalizedLists(tab: WorkspaceTab): PaneTabsByPane {
  const lists: PaneTabsByPane = {}
  for (const paneId of tabPaneIds(tab)) {
    const list = paneTabsOf(tab, paneId)
    if (list.length > 1 || (list.length === 1 && list[0].id !== paneId))
      lists[paneId] = list
  }
  return lists
}

function withActiveScreen(
  tab: WorkspaceTab,
  column: number,
  screen: TabScreen,
): WorkspaceTab {
  const screens = columnScreens(tab)
  screens[column] = screen
  return { ...tab, columns: tabColumns(tab), screens }
}

/** Show `tabId` in its pane. Unchanged when it is already showing. */
export function withPaneTabActivated(
  tab: WorkspaceTab,
  paneId: string,
  tabId: string,
): WorkspaceTab {
  const column = tabPaneIds(tab).indexOf(paneId)
  if (column < 0) return tab
  const list = paneTabsOf(tab, paneId)
  const entry = list.find((candidate) => candidate.id === tabId)
  if (!entry || tab.screens[column] === entry.screen) return tab
  return withPaneTabLists(withActiveScreen(tab, column, entry.screen), {
    ...normalizedLists(tab),
    [paneId]: list,
  })
}

/**
 * Open `screen` as a new tab at the end of a pane, and show it. A screen
 * the pane already holds is shown instead.
 */
export function withPaneTabAdded(
  tab: WorkspaceTab,
  paneId: string,
  screen: TabScreen,
  makeTabId: () => string = newPaneId,
): WorkspaceTab {
  const column = tabPaneIds(tab).indexOf(paneId)
  if (column < 0) return tab
  const list = paneTabsOf(tab, paneId)
  const existing = list.find((entry) => entry.screen === screen)
  if (existing) return withPaneTabActivated(tab, paneId, existing.id)
  const next = [...list, { id: makeTabId(), screen }]
  return withPaneTabLists(withActiveScreen(tab, column, screen), {
    ...normalizedLists(tab),
    [paneId]: next,
  })
}

/**
 * Close one tab of a pane. Closing the one on show brings up its nearest
 * neighbour: the tab to its right, else the one to its left, the way a
 * browser does. `null` when it is the pane's last tab: closing that is
 * closing the pane, which the caller owns.
 */
export function withPaneTabClosed(
  tab: WorkspaceTab,
  paneId: string,
  tabId: string,
): WorkspaceTab | null {
  const column = tabPaneIds(tab).indexOf(paneId)
  if (column < 0) return tab
  const list = paneTabsOf(tab, paneId)
  const index = list.findIndex((entry) => entry.id === tabId)
  if (index < 0) return tab
  if (list.length <= 1) return null
  const next = list.filter((entry) => entry.id !== tabId)
  const showing = tab.screens[column] === list[index].screen
  const base = showing
    ? withActiveScreen(tab, column, (next[index] ?? next[index - 1]).screen)
    : tab
  return withPaneTabLists(base, { ...normalizedLists(tab), [paneId]: next })
}

/** Move a pane's tab from `from` to `to` (indexes into its tab list). */
export function withPaneTabMoved(
  tab: WorkspaceTab,
  paneId: string,
  from: number,
  to: number,
): WorkspaceTab {
  const list = paneTabsOf(tab, paneId)
  if (
    from === to ||
    from < 0 ||
    to < 0 ||
    from >= list.length ||
    to >= list.length
  )
    return tab
  return withPaneTabLists(tab, {
    ...normalizedLists(tab),
    [paneId]: moveItem(list, from, to),
  })
}

/**
 * The pane a resource opened from a chat lands in as a tab: the pane right
 * beside the anchor (the chat, unless the caller named another screen), on
 * the asked-for side, when it shows a page rather than a chat. `null` when
 * there is no such pane: the caller splits one off as before, and that pane
 * is where the next resource lands. A chat's page (`forChat`) only joins that
 * chat's own pane, and a page of every chat only a shared one.
 */
export function resourcePaneFor(
  tab: WorkspaceTab,
  anchor: TabScreen = CHAT_SCREEN,
  direction: OpenDirection = 'right',
  forChat?: string,
): string | null {
  const screens = columnScreens(tab)
  const anchorIndex = anchorColumn(screens, anchor)
  if (anchorIndex < 0) return null
  const column = direction === 'right' ? anchorIndex + 1 : anchorIndex - 1
  const screen = screens[column]
  if (screen === undefined || screen === null || isChatScreen(screen))
    return null
  const paneId = tabPaneIds(tab)[column]
  return paneId && tab.paneChats?.[paneId] === forChat ? paneId : null
}

/** Whether a placement asks for anything a plain tab cannot honour. */
function needsColumnPlacement(placement: ScreenPlacement): boolean {
  return (
    placement.replaces !== undefined ||
    placement.reuseBeside === true ||
    placement.draft !== undefined ||
    placement.sizes !== undefined
  )
}

/**
 * Open `screen` in the workspace tab `tabId` the browser-tab way, or `null`
 * for the column placement to handle it:
 * - a screen already behind a tab, in this workspace tab or another, comes
 *   to the front there;
 * - a page (never a chat) without a special placement joins the resource
 *   pane beside the chat as a new tab.
 *
 * A screen already on show anywhere is the column placement's to focus,
 * as before.
 */
export function withScreenInPaneTabs(
  tabs: readonly WorkspaceTab[],
  tabId: string,
  screen: TabScreen,
  placement: ScreenPlacement = {},
  makeTabId: () => string = newPaneId,
): { tabs: WorkspaceTab[]; activeTabId: string } | null {
  const target = tabs.find((candidate) => candidate.id === tabId)
  if (!target) return null
  if (tabs.some((candidate) => candidate.screens.includes(screen))) return null
  const ordered = [target, ...tabs.filter((candidate) => candidate !== target)]
  for (const candidate of ordered) {
    const found = findPaneTab(candidate, screen)
    if (!found) continue
    const next = withPaneTabActivated(candidate, found.paneId, found.entry.id)
    return {
      tabs: tabs.map((entry) => (entry.id === candidate.id ? next : entry)),
      activeTabId: candidate.id,
    }
  }
  if (isChatScreen(screen) || needsColumnPlacement(placement)) return null
  const paneId = resourcePaneFor(
    target,
    placement.relativeTo,
    placement.direction,
    placement.forChat,
  )
  if (!paneId) return null
  const next = withPaneTabAdded(target, paneId, screen, makeTabId)
  return {
    tabs: tabs.map((entry) => (entry.id === target.id ? next : entry)),
    activeTabId: target.id,
  }
}
