/**
 * The pane that fills its workspace tab for a while. The others stay open and
 * mounted behind it, at their widths, and come back with the same key.
 *
 * This window's own and gone with a reload: it is a look, not the layout.
 */

import { useSyncExternalStore } from 'react'

/** Marks a pane that is out of sight because another one fills the tab. */
export const AWAY_ATTR = 'data-pane-away'

let full: string | null = null
const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function getFullPane(): string | null {
  return full
}

export function setFullPane(paneId: string | null): void {
  if (full === paneId) return
  full = paneId
  for (const listener of [...listeners]) listener()
}

export function useFullPane(): string | null {
  return useSyncExternalStore(subscribe, getFullPane, getFullPane)
}

/** Whoever is sent to a pane that is out of sight gets all of them back. The
    mark goes at once: what is hidden can't take the focus. */
export function bringBack(root: HTMLElement): void {
  if (!root.hasAttribute(AWAY_ATTR)) return
  root.removeAttribute(AWAY_ATTR)
  setFullPane(null)
}
