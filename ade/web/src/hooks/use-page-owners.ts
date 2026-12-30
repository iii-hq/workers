/**
 * Tells the ADE worker whose a page is. A page says it when its script
 * registers it (`PageRegistration.belongsTo`), which only a browser sees; the
 * worker needs it when an agent opens the page (`ade::workspace::open`). So
 * the layout document both read keeps it, under `pageOwners`, by screen
 * (`ade/src/functions/chat_panels.rs` reads it).
 *
 * Kept when a page goes: an agent may open it before a browser has loaded it
 * again.
 */

import { useEffect, useRef } from 'react'
import { useExtPages } from '@/lib/ui-slots'
import type { WorkspaceLayoutValue } from '@/lib/workspace-layout'
import { screenForExtPage } from '@/lib/workspace-tabs'

const PAGE_OWNERS_KEY = 'pageOwners'

type Page = { id: string; belongsTo?: 'chat' | 'workspace' }

/** `layout` with what `pages` say about themselves; the same object when it
    says so already. */
export function withPageOwners(
  layout: WorkspaceLayoutValue,
  pages: readonly Page[],
): WorkspaceLayoutValue {
  const kept = layout[PAGE_OWNERS_KEY]
  const before: Record<string, unknown> =
    kept && typeof kept === 'object' && !Array.isArray(kept) ? { ...kept } : {}
  const after = { ...before }
  // The last registration of an id wins, as in `getExtPage`.
  for (const { id, belongsTo } of pages) {
    if (belongsTo) after[screenForExtPage(id)] = belongsTo
    else delete after[screenForExtPage(id)]
  }
  const screens = Object.keys(after)
  const same =
    screens.length === Object.keys(before).length &&
    screens.every((screen) => after[screen] === before[screen])
  return same ? layout : { ...layout, [PAGE_OWNERS_KEY]: after }
}

/** Only a page that registers makes a write, never a change of the layout:
    two browsers with different versions of a page would answer each other
    for good. */
export function usePageOwners(
  /** Null until the server's copy is read, and where there is none. */
  layout: WorkspaceLayoutValue | null,
  write: (
    change: (layout: WorkspaceLayoutValue) => WorkspaceLayoutValue,
  ) => void,
): void {
  const pages = useExtPages()
  const ready = layout !== null
  const latest = useRef({ layout, write })
  latest.current = { layout, write }
  useEffect(() => {
    const { layout, write } = latest.current
    if (!ready || layout === null) return
    if (withPageOwners(layout, pages) === layout) return
    write((stored) => withPageOwners(stored, pages))
  }, [ready, pages])
}
