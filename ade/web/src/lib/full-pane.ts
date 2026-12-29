/**
 * The pane that fills its workspace tab for a while. The others stay open and
 * mounted behind it, at their widths.
 *
 * It holds as long as nothing new is behind it: a pane that is opened, or a
 * page opened into one of the hidden ones, wants to be seen, and brings all of
 * them back. This window's own and gone with a reload: a look, not the layout.
 */

import { useSyncExternalStore } from 'react'
import { tabPaneIds, type WorkspaceTab } from '@/lib/workspace-tabs'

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
  set(null)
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
