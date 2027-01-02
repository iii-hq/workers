/**
 * What agents changed in the stored workspace layout, applied to a window's own.
 *
 * A window writes its tabs into the stored layout twice: as `tabs`, which
 * `ade::workspace::open` and `close` edit, and as `written`, which only windows
 * write. The difference is what functions changed since, however many of them
 * and however long ago. The write that takes it over sets both to the same
 * again, so it is taken over once.
 */

import { withOwnIds } from '@/lib/layout-ids'
import {
  defaultTabs,
  parseActivation,
  parseWorkspaceTabs,
  tabColumns,
  tabPaneIds,
  type WorkspaceTab,
  withColumnAdded,
  withPaneRemoved,
  withScreenDetached,
} from '@/lib/workspace-tabs'
import type { WorkspaceLayoutValue } from './workspace-layout'

/** The stored layout as a window last knew it. */
export interface KnownLayout {
  /** The window's write it goes back to. */
  writeId?: string
  tabs: WorkspaceTab[]
  activatedAt: number
}

export function knownLayout(layout: WorkspaceLayoutValue): KnownLayout {
  const tabs = parseWorkspaceTabs(layout)
  return {
    writeId: writtenLayout(layout)?.writeId,
    // A function that finds nothing stored starts from the default tabs, too.
    tabs: tabs.length > 0 ? tabs : defaultTabs(),
    activatedAt: parseActivation(layout)?.at ?? 0,
  }
}

export function writtenLayout(
  layout: WorkspaceLayoutValue,
): KnownLayout | undefined {
  const written = layout.written as Partial<KnownLayout> | undefined
  if (typeof written?.writeId !== 'string') return undefined
  return {
    writeId: written.writeId,
    tabs: parseWorkspaceTabs(written),
    activatedAt: written.activatedAt ?? 0,
  }
}

/** What is left once the ADE worker has stored a layout: it sorts the keys, and
    a column's width may change in its last digit. */
function sorted(value: unknown): unknown {
  if (typeof value === 'number') return Math.round(value * 1e9) / 1e9
  if (Array.isArray(value)) return value.map(sorted)
  if (!value || typeof value !== 'object') return value
  return Object.fromEntries(
    Object.entries(value)
      .sort(([a], [b]) => (a < b ? -1 : 1))
      .map(([key, item]) => [key, sorted(item)]),
  )
}

export function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(sorted(a)) === JSON.stringify(sorted(b))
}

const shown = (tab: WorkspaceTab) =>
  tab.screens.filter((screen) => screen !== null)

/** `tab` beside a window's own ones, sharing no id with the window it is from. */
function copied(tab: WorkspaceTab): WorkspaceTab {
  return parseWorkspaceTabs(withOwnIds({ tabs: [tab] }, false))[0]
}

function without(tab: WorkspaceTab, screens: readonly string[]): WorkspaceTab {
  return screens.reduce((next, screen) => {
    const column = next.screens.indexOf(screen)
    if (column < 0) return next
    return tabColumns(next) === 1
      ? withScreenDetached(next, column)
      : withPaneRemoved(next, tabPaneIds(next)[column])
  }, tab)
}

function withColumns(tab: WorkspaceTab, screens: readonly string[]) {
  return screens.reduce((next, screen) => {
    const wider = withColumnAdded(next, 'right')
    if (wider === next) return next
    const columns = tabColumns(wider)
    const list = Array.from({ length: columns }, (_, i) =>
      i === columns - 1 ? screen : (wider.screens[i] ?? null),
    )
    return { ...wider, screens: list }
  }, tab)
}

/** `own` with everything functions changed from `known` to `stored`. */
export function withFunctionChanges(
  own: WorkspaceLayoutValue,
  known: KnownLayout,
  stored: WorkspaceLayoutValue,
): WorkspaceLayoutValue {
  let tabs = parseWorkspaceTabs(own)
  /** Where a stored tab is in this window. */
  const here = new Map<string, string>()
  const add = (tab: WorkspaceTab) => {
    const copy = copied(tab)
    here.set(tab.id, copy.id)
    tabs = [...tabs, copy]
  }

  const after = parseWorkspaceTabs(stored)
  for (const tab of after) {
    const before = known.tabs.find((entry) => entry.id === tab.id)
    if (same(before, tab)) continue
    const mine = tabs.find((entry) => entry.id === tab.id)
    if (!before) {
      if (!mine) add(tab)
      continue
    }
    if (same(mine, before)) {
      tabs = tabs.map((entry) => (entry === mine ? tab : entry))
      continue
    }
    const opened = shown(tab).filter((s) => !before.screens.includes(s))
    if (mine) {
      // Changed here too: only the opened and closed screens come along.
      const closed = shown(before).filter((s) => !tab.screens.includes(s))
      const missing = opened.filter((s) => !mine.screens.includes(s))
      tabs = tabs.map((entry) =>
        entry === mine ? withColumns(without(entry, closed), missing) : entry,
      )
    } else if (opened.length > 0) {
      // From another window: the tab it was opened in, beside this one's.
      add(tab)
    }
  }

  const activation = parseActivation(stored)
  if (activation?.by !== 'function' || activation.at === known.activatedAt)
    return same(tabs, parseWorkspaceTabs(own)) ? own : { ...own, tabs }

  const target = after.find((tab) => tab.id === activation.tabId)
  if (target && !here.has(target.id)) {
    const place =
      tabs.find((tab) => tab.id === target.id) ??
      tabs.find((tab) => shown(target).every((s) => tab.screens.includes(s)))
    if (place) here.set(target.id, place.id)
    else add(target)
  }
  return {
    ...own,
    tabs,
    activeTabId: here.get(activation.tabId) ?? activation.tabId,
    activatedAt: activation.at,
    activatedBy: 'function',
  }
}
