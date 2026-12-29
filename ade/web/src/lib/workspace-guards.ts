/** Unsaved-work registry per tab and pane; closing either asks first. */

import { useEffect, useSyncExternalStore } from 'react'

export interface DirtyEntry {
  tabId: string
  paneId: string
  reason: string
}

const entries = new Map<string, DirtyEntry>()
const listeners = new Set<() => void>()
let snapshot: DirtyEntry[] = []

function key(tabId: string, paneId: string): string {
  return JSON.stringify([tabId, paneId])
}

function emit(): void {
  snapshot = [...entries.values()]
  for (const listener of listeners) listener()
}

/** Mark a pane dirty (`reason` names the work) or clean (`false`). */
export function setPaneDirty(
  tabId: string,
  paneId: string,
  reason: string | false,
): void {
  const k = key(tabId, paneId)
  withdrawn.delete(k)
  if (reason === false) {
    if (!entries.delete(k)) return
  } else {
    const current = entries.get(k)
    if (current?.reason === reason) return
    entries.set(k, { tabId, paneId, reason })
  }
  emit()
}

const outOfSight = new Set<string>()
/** Taken back by a page out of sight, which still has the work in it. */
const withdrawn = new Set<string>()

/** The tabs mounted behind the one on screen. */
export function setTabsOutOfSight(tabIds: readonly string[]): void {
  outOfSight.clear()
  for (const id of tabIds) outOfSight.add(id)
}

/**
 * What a page says about its own work. Not heard while its tab is out of
 * sight: a page takes its reason back when its effects are cleaned up, and
 * there that means hidden, with the unsaved work still in it.
 */
export function reportPaneDirty(
  tabId: string,
  paneId: string,
  reason: string | false,
): void {
  if (!outOfSight.has(tabId)) setPaneDirty(tabId, paneId, reason)
  else if (reason === false && entries.has(key(tabId, paneId)))
    withdrawn.add(key(tabId, paneId))
}

/** What a tab's pages took back out of sight is gone: they came back without it, or were unmounted. */
export function dropWithdrawnDirty(tabId: string): void {
  for (const k of [...withdrawn]) {
    const entry = entries.get(k)
    if (!entry) withdrawn.delete(k)
    else if (entry.tabId === tabId) setPaneDirty(tabId, entry.paneId, false)
  }
}

/** Drop every reason a tab's panes registered (the tab is gone). */
export function clearTabDirty(tabId: string): void {
  let changed = false
  for (const [k, entry] of entries) {
    if (entry.tabId === tabId) {
      entries.delete(k)
      changed = true
    }
  }
  if (changed) emit()
}

/** Drop entries whose tab or pane no longer exists in the layout. */
export function pruneDirty(
  tabIds: Set<string>,
  paneIdsByTab: Map<string, Set<string>>,
): void {
  let changed = false
  for (const [k, entry] of entries) {
    const panes = paneIdsByTab.get(entry.tabId)
    if (!tabIds.has(entry.tabId) || (panes && !panes.has(entry.paneId))) {
      entries.delete(k)
      changed = true
    }
  }
  if (changed) emit()
}

export function dirtyReasonsForTab(tabId: string): string[] {
  return snapshot.filter((e) => e.tabId === tabId).map((e) => e.reason)
}

export function dirtyReasonsForPane(tabId: string, paneId: string): string[] {
  return snapshot
    .filter((e) => e.tabId === tabId && e.paneId === paneId)
    .map((e) => e.reason)
}

export function anyDirty(): boolean {
  return snapshot.length > 0
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function useDirtyEntries(): DirtyEntry[] {
  return useSyncExternalStore(
    subscribe,
    () => snapshot,
    () => snapshot,
  )
}

/** Guard a pane for as long as `reason` is set; cleared on unmount. */
export function usePaneDirty(
  tabId: string,
  paneId: string,
  reason: string | false,
): void {
  useEffect(() => {
    setPaneDirty(tabId, paneId, reason)
    return () => setPaneDirty(tabId, paneId, false)
  }, [tabId, paneId, reason])
}

/** Test seam. */
export function resetDirtyRegistry(): void {
  entries.clear()
  outOfSight.clear()
  withdrawn.clear()
  emit()
}
