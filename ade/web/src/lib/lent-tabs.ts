/**
 * The row of a panel: its pages' tabs, and in the place of a page that lends
 * its own tabs (`PageRenderProps.lendTabs`) those, side by side with the rest.
 *
 * The layout keeps one entry for the page, as it always did. What a page lends
 * is this window's, comes with the page and goes with it. It is data the
 * console draws, and a title or an icon may be a website's: titles are plain
 * text, icons are pictures in a `data:` address, or they aren't shown.
 */

import type { PaneTab } from '@/lib/pane-tabs'
import { moveItem } from '@/lib/reorder'
import type { LentTab, LentTabs } from '@/types/injectable-ui'

/** What the pages of a panel lend, by the id of the page's own tab. */
export type LentByPage = ReadonlyMap<string, LentTabs>

/** One tab of the row. */
export interface RowTab {
  /** Unique in the row. */
  key: string
  /** The page's own tab (`PaneTab.id`). */
  page: string
  /** With the tab the page lends; without one it is the page's own. */
  lent?: LentTab
}

const MAX_TITLE = 200
/** 64 KB as base64, and the start of the address. */
const MAX_ICON = 88_000

function shownTab(tab: LentTab): LentTab {
  const { icon } = tab
  const isPicture =
    typeof icon === 'string' &&
    icon.length <= MAX_ICON &&
    /^data:image\/[\w.+-]+[;,]/i.test(icon)
  return {
    ...tab,
    title: String(tab.title).slice(0, MAX_TITLE),
    detail: tab.detail?.slice(0, MAX_TITLE),
    icon: isPicture ? icon : undefined,
  }
}

export function rowTabs(
  pages: readonly PaneTab[],
  lent: LentByPage,
): RowTab[] {
  return pages.flatMap((page): RowTab[] => {
    const seen = new Set<string>()
    const tabs = (lent.get(page.id)?.tabs ?? []).filter(({ id }) => {
      if (seen.has(id)) return false
      seen.add(id)
      return true
    })
    // There is always a way to the page, also when it has nothing to lend.
    if (tabs.length === 0) return [{ key: page.id, page: page.id }]
    return tabs.map((tab) => ({
      key: JSON.stringify([page.id, tab.id]),
      page: page.id,
      lent: shownTab(tab),
    }))
  })
}

/** The tab on show: the page in front, and which of its own it shows. */
export function activeRowTab(
  row: readonly RowTab[],
  front: string,
  lent: LentByPage,
): string | undefined {
  const own = row.filter(({ page }) => page === front)
  const activeId = lent.get(front)?.activeId
  return (own.find((tab) => tab.lent?.id === activeId) ?? own[0])?.key
}

export type RowMove =
  /** A page, with all it lends, among the pages of the panel. */
  | { page: string; from: number; to: number }
  /** One of a page's tabs among its own. */
  | { page: string; lentId: string; beforeId: string | null }

/** What dropping the tab at `from` in the place of the one at `to` means. */
export function rowMove(
  row: readonly RowTab[],
  from: number,
  to: number,
): RowMove | null {
  const [tab, target] = [row[from], row[to]]
  if (!tab || !target || from === to) return null
  if (tab.lent && tab.page === target.page) {
    const own = moveItem(row, from, to).filter(({ page }) => page === tab.page)
    const next = own[own.findIndex(({ key }) => key === tab.key) + 1]
    return {
      page: tab.page,
      lentId: tab.lent.id,
      beforeId: next?.lent?.id ?? null,
    }
  }
  const pages = [...new Set(row.map(({ page }) => page))]
  return {
    page: tab.page,
    from: pages.indexOf(tab.page),
    to: pages.indexOf(target.page),
  }
}

/** Whether the panel's page goes with the tab `id` that the person has closed:
    it was the last one. `now` is what the page lends once it is closed. */
export function wasLastTab(
  before: LentTabs | undefined,
  now: LentTabs | undefined,
  id: string,
): boolean {
  const others = (lent: LentTabs | undefined) =>
    (lent?.tabs ?? []).some((tab) => tab.id !== id)
  return !others(before) && !others(now)
}

const SHOWN = [
  'id',
  'title',
  'icon',
  'glyph',
  'state',
  'mark',
  'hint',
  'detail',
  'unsaved',
  'preview',
  'tone',
] as const satisfies readonly (keyof LentTab)[]

/** Whether the row looks the same with either. A page may lend again whenever
    it draws, and drawing the row draws the page. */
export function looksTheSame(a: LentTabs, b: LentTabs): boolean {
  return (
    a.activeId === b.activeId &&
    a.onNew?.label === b.onNew?.label &&
    !a.onMove === !b.onMove &&
    !a.onKeep === !b.onKeep &&
    !a.onRename === !b.onRename &&
    !a.menu === !b.menu &&
    !a.tabs === !b.tabs &&
    a.tabs?.length === b.tabs?.length &&
    (a.tabs ?? []).every((tab, index) =>
      SHOWN.every((field) => tab[field] === b.tabs?.[index]?.[field]),
    )
  )
}

export interface LentStore {
  get: () => LentByPage
  subscribe: (changed: () => void) => () => void
  lend: (page: string, tabs: LentTabs | null) => void
}

/**
 * What the pages of one panel lend to its row. Beside React's state, so that
 * only the row is drawn again when a page lends something new, and no page.
 */
export function createLentStore(): LentStore {
  const latest = new Map<string, LentTabs>()
  const listeners = new Set<() => void>()
  let shown: LentByPage = new Map()
  const put = (page: string, tabs: LentTabs | null) => {
    const next = new Map(shown)
    if (tabs) next.set(page, tabs)
    else next.delete(page)
    shown = next
    for (const changed of listeners) changed()
  }
  return {
    get: () => shown,
    subscribe: (changed) => {
      listeners.add(changed)
      return () => listeners.delete(changed)
    },
    lend: (page, tabs) => {
      const before = shown.get(page)
      if (!tabs) {
        latest.delete(page)
        if (before) put(page, null)
        return
      }
      latest.set(page, tabs)
      if (before && looksTheSame(before, tabs)) return
      // What is pressed goes to what the page gave last.
      const now = () => latest.get(page)
      put(page, {
        ...tabs,
        onSelect: (id) => now()?.onSelect(id),
        onClose: async (id) => (await now()?.onClose(id)) ?? false,
        onMove: tabs.onMove && ((...move) => now()?.onMove?.(...move)),
        onKeep: tabs.onKeep && ((id) => now()?.onKeep?.(id)),
        onRename: tabs.onRename && ((...name) => now()?.onRename?.(...name)),
        menu: tabs.menu && ((id) => now()?.menu?.(id) ?? []),
        onNew: tabs.onNew && {
          label: tabs.onNew.label,
          run: () => now()?.onNew?.run(),
        },
      })
    },
  }
}
