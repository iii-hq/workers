import { browserListState } from '@/lib/browser-list-state'
import {
  isDefaultSidebarRowLayout,
  resolveSidebarRowLayout,
  type SidebarRowLayout,
  type StoredSidebarRowLayout,
  storedSidebarRowLayout,
} from '@/lib/sidebar-row-layout'

/**
 * How this browser lays out a chat's row, kept as pins and the list's order
 * are. A layout equal to the default is not stored, so a later default still
 * reaches it.
 */
export const SIDEBAR_ROW_LAYOUT_KEY = 'iii-chat-row-layout'

function parse(raw: string | null): StoredSidebarRowLayout {
  if (!raw) return {}
  const value: unknown = JSON.parse(raw)
  if (!value || typeof value !== 'object') return {}
  return Object.fromEntries(
    Object.entries(value).flatMap(([line, items]) =>
      Array.isArray(items)
        ? [[line, items.filter((item) => typeof item === 'string')]]
        : [],
    ),
  )
}

/* The layout that belongs to what is stored. The list reads the store again
   when it opens: the same text is the same object, or every row would draw a
   second time. One that could not be stored belongs to the text it left. */
let last: { raw: string | null; layout: SidebarRowLayout } | undefined

function storedText(): string | null {
  try {
    return localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)
  } catch {
    return null
  }
}

function resolved(raw: string | null): SidebarRowLayout {
  try {
    return resolveSidebarRowLayout(parse(raw))
  } catch {
    return resolveSidebarRowLayout({})
  }
}

function load(): SidebarRowLayout {
  const raw = storedText()
  if (last?.raw !== raw || !last) last = { raw, layout: resolved(raw) }
  return last.layout
}

function save(layout: SidebarRowLayout): void {
  try {
    if (isDefaultSidebarRowLayout(layout)) {
      localStorage.removeItem(SIDEBAR_ROW_LAYOUT_KEY)
    } else {
      localStorage.setItem(
        SIDEBAR_ROW_LAYOUT_KEY,
        JSON.stringify(storedSidebarRowLayout(layout)),
      )
    }
  } catch {
    /* Private mode or a full store: it lasts as long as the page. */
  }
  last = { raw: storedText(), layout }
}

/* One object between changes: every row of the list reads it. */
const rowLayout = browserListState(SIDEBAR_ROW_LAYOUT_KEY, load, save)

export const readSidebarRowLayout = rowLayout.read

/** The layout as it reads once it is saved: spacers are numbered by position. */
export function savedSidebarRowLayout(
  layout: SidebarRowLayout,
): SidebarRowLayout {
  return resolveSidebarRowLayout(storedSidebarRowLayout(layout))
}

/** Keep a layout, here and in this browser's other tabs. */
export function saveSidebarRowLayout(layout: SidebarRowLayout): void {
  rowLayout.update(() => savedSidebarRowLayout(layout))
}

/** This browser's row layout, live: for the chat list and for its editor. */
export const useSidebarRowLayout = rowLayout.use
