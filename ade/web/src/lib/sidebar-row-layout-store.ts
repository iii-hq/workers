import { createPrefStore } from '@iii-workers/editor-prefs'
import { browserListState } from '@/lib/browser-list-state'
import { looksLike } from '@/lib/sidebar-row-arrange'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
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
/** What an agent arranged, over it. */
export const AGENT_ROW_LAYOUT_KEY = 'iii-chat-row-layout-agent'

function parseLines(value: unknown): StoredSidebarRowLayout {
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
    return resolveSidebarRowLayout(raw ? parseLines(JSON.parse(raw)) : {})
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

interface AgentRows {
  /** The last changes this browser took, so that none is shown again after
   *  Undo; more than one can be on its way at once. */
  taken: readonly string[]
  /** As a person's layout is stored; null while no agent's lies over it. */
  rows: StoredSidebarRowLayout | null
}

/** More than agents can change in the seconds a change waits for a window. */
const MOST_TAKEN = 8

/* What the person arranged is never touched, so undoing is taking this away,
   however often the agent changed it. */
const agentRows = createPrefStore<AgentRows>({
  key: AGENT_ROW_LAYOUT_KEY,
  event: 'iii:chat-row-layout-agent',
  defaults: { taken: [], rows: null },
  parse: ({ taken, rows }) => ({
    taken: Array.isArray(taken)
      ? taken.filter((id) => typeof id === 'string')
      : [],
    rows: rows && typeof rows === 'object' ? parseLines(rows) : null,
  }),
})

/* As `last`: the same rows are the same object, whatever else changed. */
let agentLast:
  | { rows: StoredSidebarRowLayout; text: string; layout: SidebarRowLayout }
  | undefined

function agentLayout(
  rows: StoredSidebarRowLayout | null,
): SidebarRowLayout | null {
  if (!rows) return null
  if (agentLast?.rows !== rows) {
    const text = JSON.stringify(rows)
    const layout =
      agentLast?.text === text
        ? agentLast.layout
        : resolveSidebarRowLayout(rows)
    agentLast = { rows, text, layout }
  }
  return agentLast.layout
}

/** What the rows show now. Straight from the storage: a window without a chat
 *  list isn't told of another tab's change. */
export const readSidebarRowLayout = (): SidebarRowLayout =>
  agentLayout(agentRows.read().rows) ?? load()

/** This browser's row layout, live: for the chat list and for its editor. */
export function useSidebarRowLayout(): SidebarRowLayout {
  const own = rowLayout.use()
  const [{ rows }] = agentRows.use()
  return agentLayout(rows) ?? own
}

/** The layout as it reads once it is saved: spacers are numbered by position. */
export function savedSidebarRowLayout(
  layout: SidebarRowLayout,
): SidebarRowLayout {
  return resolveSidebarRowLayout(storedSidebarRowLayout(layout))
}

/** The person's own first: another tab hears of the two one after the other,
 *  and draws the agent's until both are there. */
function saveOwn(layout: SidebarRowLayout): void {
  rowLayout.update(() => layout)
  undoAgentRows()
}

/** A layout over the person's own, or none where it looks like that one: then
 *  there is nothing to undo. */
const over = (layout: SidebarRowLayout): StoredSidebarRowLayout | null =>
  looksLike(layout, load()) ? null : storedSidebarRowLayout(layout)

/** Keep what a person arranged, here and in this browser's other tabs. They
 *  arrange what is on the screen: while that is an agent's, it stays one, and
 *  Undo is still back at what they had before the agent. */
export function saveSidebarRowLayout(layout: SidebarRowLayout): void {
  const saved = savedSidebarRowLayout(layout)
  if (agentRows.read().rows) agentRows.write({ rows: over(saved) })
  else rowLayout.update(() => saved)
}

/** Back to iii's own arrangement, whatever the person or an agent made of it. */
export const resetSidebarRowLayout = (): void =>
  saveOwn(DEFAULT_SIDEBAR_ROW_LAYOUT)

export const useAgentRows = (): AgentRows => agentRows.use()[0]

export const takenAgentRowChanges = (): readonly string[] =>
  agentRows.read().taken

/** Take an agent's change. */
export function takeAgentRows(change: string, layout: SidebarRowLayout): void {
  const taken = [...takenAgentRowChanges(), change].slice(-MOST_TAKEN)
  agentRows.write({ taken, rows: over(layout) })
}

/** Back to what the person had. */
export function undoAgentRows(): void {
  if (agentRows.read().rows) agentRows.write({ rows: null })
}

/** Make the agent's arrangement the person's. */
export function keepAgentRows(): void {
  const layout = agentLayout(agentRows.read().rows)
  if (layout) saveOwn(layout)
}
