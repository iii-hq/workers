/* A comparison of two refs is not saved with a pane's tabs: after a reload it
   is gone. A pane that only leaves the screen with its chat is another matter:
   its comparisons wait here, in this browser tab, until it is back on the same
   folder. Unsaved edits do the same (`keepUnsavedEdits`). */

import type { OpenTab, TabsState } from './tabs'

interface Kept {
  folder: string
  tabs: readonly OpenTab[]
  active: string | null
}

const kept = new Map<string, Kept>()

export function keepComparisons(paneKey: string, folder: string | null, state: TabsState): void {
  const tabs = state.tabs.filter((tab) => tab.target.kind === 'compare')
  if (paneKey === '' || folder === null || tabs.length === 0) return
  const active = tabs.some((tab) => tab.id === state.active) ? state.active : null
  kept.set(paneKey, { folder, tabs, active })
}

/** `base` with what was kept for the pane on `folder`, once. */
export function withKeptComparisons(paneKey: string, folder: string, base: TabsState): TabsState {
  const own = kept.get(paneKey)
  kept.delete(paneKey)
  if (own?.folder !== folder) return base
  const back = own.tabs.filter(({ id }) => !base.tabs.some((tab) => tab.id === id))
  return { tabs: [...base.tabs, ...back], active: own.active ?? base.active }
}
