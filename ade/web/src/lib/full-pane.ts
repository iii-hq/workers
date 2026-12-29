/**
 * The pane that fills its workspace tab for a while. The others stay open and
 * mounted behind it, at their widths.
 *
 * It holds as long as nothing new is behind it: a pane that is opened, or a
 * page opened into one of the hidden ones, wants to be seen, and brings all of
 * them back. This window's own and gone with a reload: a look, not the layout.
 */

import { useSyncExternalStore } from 'react'
import {
  isChatScreen,
  type TabScreen,
  tabPaneIds,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'

/** Marks a pane that is out of sight because another one fills the tab. */
export const AWAY_ATTR = 'data-pane-away'

interface FullPane {
  paneId: string
  /** What was hidden behind it, as `behind` names it. */
  hidden: ReadonlySet<string>
}

let full: FullPane | null = null
const listeners = new Set<() => void>()

function set(next: FullPane | null): void {
  if (full === next) return
  full = next
  for (const listener of [...listeners]) listener()
}

/** The other panes of `tab`, each with the page in front of it. */
function behind(tab: WorkspaceTab, paneId: string): string[] {
  return tabPaneIds(tab).flatMap((id, column) =>
    id === paneId ? [] : [JSON.stringify([id, tab.screens[column] ?? null])],
  )
}

export function expandPane(tab: WorkspaceTab, paneId: string): void {
  const hidden = behind(tab, paneId)
  if (tabPaneIds(tab).includes(paneId) && hidden.length > 0)
    set({ paneId, hidden: new Set(hidden) })
}

export function showAllPanes(): void {
  opening = null
  set(null)
}

/** The page closed last in each workspace tab: what the key brings back where
    only the chat is left. */
const closedLast = new Map<string, TabScreen>()

export function noteClosing(tab: WorkspaceTab, paneId: string): void {
  const screen = tab.screens[tabPaneIds(tab).indexOf(paneId)]
  if (screen && !isChatScreen(screen)) closedLast.set(tab.id, screen)
}

/** The tab whose next new pane fills it, with the panes it has until then. */
let opening: { tabId: string; panes: ReadonlySet<string> } | null = null

/**
 * The key: the pane in use fills the tab, or all of them come back. With the
 * chat alone on screen it opens the page closed last beside it, or an empty
 * pane (`null`), and that one fills the tab as soon as it is there.
 */
export function toggleFullPane(
  tab: WorkspaceTab,
  used: string | undefined,
  open: (screen: TabScreen | null) => void,
): void {
  if (fullPaneOf(tab)) return showAllPanes()
  const ids = tabPaneIds(tab)
  if (ids.length > 1) return expandPane(tab, used ?? ids[0])
  if (!opensFull(tab)) return
  opening = { tabId: tab.id, panes: new Set(ids) }
  open(closedLast.get(tab.id) ?? null)
}

/** Whether the key opens a page here: a page alone fills the tab already. */
export function opensFull(tab: WorkspaceTab): boolean {
  const [screen, ...others] = tab.screens
  return others.length === 0 && !!screen && isChatScreen(screen)
}

/** The tab on screen changed: if that is the pane the key opened, it fills it. */
export function fillWithOpened(tab: WorkspaceTab): void {
  if (!opening) return
  const { tabId, panes } = opening
  const opened = tabPaneIds(tab).find((id) => !panes.has(id))
  if (tabId === tab.id && opened === undefined) return
  opening = null
  if (tabId === tab.id && opened !== undefined) expandPane(tab, opened)
}

/** The pane that fills `tab` right now, if one does. */
export function fullPaneOf(tab: WorkspaceTab): string | null {
  if (!full || !tabPaneIds(tab).includes(full.paneId)) return null
  const { paneId, hidden } = full
  const others = behind(tab, paneId)
  return others.length > 0 && others.every((pane) => hidden.has(pane))
    ? paneId
    : null
}

export function useFullPane(tab: WorkspaceTab): string | null {
  useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => full,
    () => full,
  )
  return fullPaneOf(tab)
}

/** Whoever is sent to a pane that is out of sight gets all of them back. The
    mark goes at once: what is hidden can't take the focus. */
export function bringBack(root: HTMLElement): void {
  if (!root.hasAttribute(AWAY_ATTR)) return
  root.removeAttribute(AWAY_ATTR)
  showAllPanes()
}
