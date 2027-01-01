/**
 * The pane that fills its workspace tab for a while. The others stay open and
 * mounted behind it, at their widths.
 *
 * It holds as long as nothing new is behind it: a pane that is opened, or a
 * page opened into one of the hidden ones, wants to be seen, and brings all of
 * them back. This window's own and gone with a reload: a look, not the layout.
 */

import { useSyncExternalStore } from 'react'
import { chatOfPanel, chatsShownIn } from '@/lib/chats-on-screen'
import {
  isChatScreen,
  type TabScreen,
  tabPaneIds,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'

/** Marks a pane that is out of sight because another one fills the tab. */
export const AWAY_ATTR = 'data-pane-away'

interface FullPane {
  tabId: string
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
    set({ tabId: tab.id, paneId, hidden: new Set(hidden) })
}

export function showAllPanes(): void {
  opening = null
  set(null)
}

interface ClosedPage {
  tabId: string
  /** The chat it stood beside; none for a page every chat shows. */
  chatId?: string
  screen: TabScreen
}

/** The page closed last in each workspace tab beside each chat, newest last:
    what the key brings back where only that chat is left. */
const closedLast = new Map<string, ClosedPage>()

export function noteClosing(tab: WorkspaceTab, paneId: string): void {
  const screen = tab.screens[tabPaneIds(tab).indexOf(paneId)]
  if (!screen || isChatScreen(screen)) return
  const chatId = chatOfPanel(tab, paneId)?.chatId
  const key = JSON.stringify([tab.id, chatId])
  closedLast.delete(key)
  closedLast.set(key, { tabId: tab.id, chatId, screen })
}

function lastClosedIn(tab: WorkspaceTab): TabScreen | null {
  const chats = chatsShownIn(tab).map((chat) => chat.chatId)
  const closed = [...closedLast.values()].filter(
    ({ tabId, chatId }) =>
      tabId === tab.id && (chatId === undefined || chats.includes(chatId)),
  )
  return closed.at(-1)?.screen ?? null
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
  const ids = tabPaneIds(tab)
  if (fullPaneOf(tab)) showAllPanes()
  else if (ids.length > 1) expandPane(tab, used ?? ids[0])
  else if (opensFull(tab)) {
    opening = { tabId: tab.id, panes: new Set(ids) }
    open(lastClosedIn(tab))
  }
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

/** The tab on screen changed. A pane that doesn't fill it any more, because its
    chat left or something new came, doesn't do so again by itself. */
export function endFullPane(tab: WorkspaceTab): void {
  if (full?.tabId === tab.id && !fullPaneOf(tab)) set(null)
}

/** The pane that fills `tab` right now, if one does. */
export function fullPaneOf(tab: WorkspaceTab): string | null {
  return expandedPane(tab, full)
}

function expandedPane(
  tab: WorkspaceTab,
  current: FullPane | null,
): string | null {
  // Two tabs may have panes of the same id.
  if (current?.tabId !== tab.id) return null
  if (!tabPaneIds(tab).includes(current.paneId)) return null
  const { paneId, hidden } = current
  const others = behind(tab, paneId)
  return others.length > 0 && others.every((pane) => hidden.has(pane))
    ? paneId
    : null
}

export function useFullPane(tab: WorkspaceTab): string | null {
  const current = useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => full,
    () => full,
  )
  return expandedPane(tab, current)
}

/** Whoever is sent to a pane that is out of sight gets all of them back. The
    mark goes at once: what is hidden can't take the focus. */
export function bringBack(root: HTMLElement): void {
  if (!root.hasAttribute(AWAY_ATTR)) return
  root.removeAttribute(AWAY_ATTR)
  showAllPanes()
}
