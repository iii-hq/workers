/**
 * Panels that belong to a chat.
 *
 * The workspace layout is one document every browser shares, and its columns
 * used to be the same whichever chat was on screen: switch chats and the
 * browser beside you still showed the page the other chat's agent was using.
 * A page opened from a chat now belongs to that chat.
 *
 * Its panels live beside the tabs in the layout document, under `chatPanels`
 * by chat id, never in a tab's own columns. A browser draws a tab as its own
 * columns plus the panels of the chats IT shows there (`projectTab`), so
 * switching chats in one browser moves nothing in another, and a reader that
 * does not know the key (an older ADE worker or console) sees the shared
 * columns exactly as before.
 *
 * Every edit runs on the drawn tab with the functions that always did it
 * (`lib/workspace-tabs.ts`, `lib/pane-tabs.ts`) and is then taken apart again
 * (`inChatView`, `lib/chat-panels-view.ts`): shared columns go back to the
 * tab, the rest to their chats. A pane is one chat's or every chat's, with all
 * the tabs in it, never both. `WorkspaceTab.paneChats` says whose a drawn pane
 * is; an edit may change it (that is what pinning does), and it is never
 * stored.
 *
 * Pane ids survive all of this, so whatever a page keeps per pane (its files,
 * its terminals, its unsaved work) comes back with the chat.
 */

import { isPaneTab, type PaneTab } from '@/lib/pane-tabs'
import { getExtPage } from '@/lib/ui-slots'
import {
  extPageIdForScreen,
  isChatScreen,
  isValidScreen,
  type OpenDirection,
  type TabScreen,
  tabPaneIds,
  type WorkspaceLayoutDocument,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'

/** One panel a chat keeps open. */
export interface ChatPanel {
  /** Stable pane id. */
  id: string
  screen: TabScreen
  /** Share of the whole tab's width, 0..1. */
  size: number
  /** Which side of its chat it is on. */
  side: OpenDirection
  /**
   * The shared pane it was dragged behind ('' = the tab's left edge), when it
   * is not right next to its chat. A tab without that pane falls back to
   * `side`.
   */
  after?: string
  /** Tabs kept in the pane, as `WorkspaceTab.paneTabs` holds them. */
  tabs?: PaneTab[]
  /** The filter an agent opened Traces here with (`lib/traces-ask.ts`). */
  asks?: unknown
}

/** Every chat's panels, by chat id. */
export type ChatPanels = Record<string, ChatPanelSet>

export interface ChatPanelSet {
  /** When they last changed, epoch ms: the longest unchanged leave first. */
  at: number
  panels: ChatPanel[]
}

/** A chat column on screen and the chat this browser shows in it. */
export interface ShownChat {
  paneId: string
  chatId: string
}

/** The chats this browser shows, by workspace tab id. */
export type ShownChats = Record<string, readonly ShownChat[]>

const CHAT_PANELS_KEY = 'chatPanels'
/** Chats whose panels are remembered, sub-agents counted. */
export const MAX_CHATS_WITH_PANELS = 300
/** A panel opened for a chat that is not on screen; the person resizes it. */
const DEFAULT_SIZE = 0.5

/** Fields a newer console added are kept (`...raw`). */
function parsePanel(value: unknown): ChatPanel | null {
  if (!value || typeof value !== 'object') return null
  const { after, tabs, ...raw } = value as Record<string, unknown>
  const { id, screen, size } = raw
  if (typeof id !== 'string' || id.length === 0) return null
  if (!isValidScreen(screen) || isChatScreen(screen)) return null
  const kept = Array.isArray(tabs) ? tabs.filter(isPaneTab) : []
  return {
    ...raw,
    id,
    screen,
    size:
      typeof size === 'number' && size > 0 && size < 1 ? size : DEFAULT_SIZE,
    side: raw.side === 'left' ? 'left' : 'right',
    ...(typeof after === 'string' ? { after } : {}),
    ...(kept.length > 0 ? { tabs: kept } : {}),
  }
}

/** Read the chats' panels defensively: the layout is shared JSON. */
export function parseChatPanels(layout: WorkspaceLayoutDocument): ChatPanels {
  const raw = layout[CHAT_PANELS_KEY]
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {}
  const all: ChatPanels = {}
  for (const [chatId, value] of Object.entries(raw)) {
    if (!value || typeof value !== 'object') continue
    const { at, panels } = value as Record<string, unknown>
    if (!Array.isArray(panels)) continue
    const kept = panels.map(parsePanel).filter((panel) => panel !== null)
    if (kept.length > 0)
      all[chatId] = { at: typeof at === 'number' ? at : 0, panels: kept }
  }
  return all
}

export function withChatPanels(
  layout: WorkspaceLayoutDocument,
  panels: ChatPanels,
): WorkspaceLayoutDocument {
  return { ...layout, [CHAT_PANELS_KEY]: panels }
}

/** `all` with one chat's panels replaced and the oldest chats let go. The
    same object when nothing changed. */
export function withPanelsOf(
  all: ChatPanels,
  chatId: string,
  next: ChatPanel[],
  now: () => number = Date.now,
): ChatPanels {
  // An agent's filter goes with the page it is for.
  const panels = next.map((panel) => {
    if (panel.asks === undefined || holdsTraces(panel)) return panel
    const { asks: _asks, ...rest } = panel
    return rest
  })
  const { [chatId]: previous, ...rest } = all
  if (JSON.stringify(previous?.panels ?? []) === JSON.stringify(panels))
    return all
  if (panels.length === 0) return rest
  const others = Object.entries(rest)
    .sort(([, a], [, b]) => b.at - a.at)
    .slice(0, MAX_CHATS_WITH_PANELS - 1)
  return Object.fromEntries([...others, [chatId, { at: now(), panels }]])
}

function screensOf(panel: ChatPanel): TabScreen[] {
  return [panel.screen, ...(panel.tabs ?? []).map((entry) => entry.screen)]
}

export const holdsTraces = (panel: ChatPanel): boolean =>
  screensOf(panel).includes('traces')

export function chatHasScreen(
  all: ChatPanels,
  chatId: string,
  screen: TabScreen,
): boolean {
  return (all[chatId]?.panels ?? []).some((panel) =>
    screensOf(panel).includes(screen),
  )
}

/**
 * Open `screen` for a chat no column shows: in front of the panel that has it,
 * else as a tab of the one beside the chat, else as a panel of its own.
 */
export function withPanelOpened(
  all: ChatPanels,
  chatId: string,
  screen: TabScreen,
  id: string,
  side: OpenDirection = 'right',
): ChatPanels {
  const panels = all[chatId]?.panels ?? []
  const target =
    panels.find((panel) => screensOf(panel).includes(screen)) ??
    panels.find((panel) => panel.side === side && panel.after === undefined)
  if (!target) {
    const panel = { id, screen, size: DEFAULT_SIZE, side }
    // Next to the chat, before the ones further out.
    return withPanelsOf(
      all,
      chatId,
      side === 'right' ? [panel, ...panels] : [...panels, panel],
    )
  }
  const tabs = screensOf(target).includes(screen)
    ? target.tabs
    : [
        ...(target.tabs ?? [{ id: target.id, screen: target.screen }]),
        { id, screen },
      ]
  const next = { ...target, screen, ...(tabs ? { tabs } : {}) }
  return withPanelsOf(
    all,
    chatId,
    panels.map((panel) => (panel === target ? next : panel)),
  )
}

/** `all` without the pane `paneId`, whichever chat has it. */
export function withoutPanel(
  all: ChatPanels,
  paneId: string,
  /** The tabs it had on screen; others stay with their chat. */
  tabIds?: readonly string[],
): ChatPanels {
  const rest = (panel: ChatPanel): ChatPanel[] => {
    const tabs =
      (tabIds && panel.tabs?.filter(({ id }) => !tabIds.includes(id))) ?? []
    if (tabs.length === 0) return []
    const front = tabs.find((tab) => tab.screen === panel.screen) ?? tabs[0]
    return [{ ...panel, id: tabs[0].id, screen: front.screen, tabs }]
  }
  return Object.entries(all).reduce(
    (next, [chatId, { panels }]) =>
      withPanelsOf(
        next,
        chatId,
        panels.flatMap((panel) =>
          panel.id === paneId ? rest(panel) : [panel],
        ),
      ),
    all,
  )
}

/** Every pane and pane tab a chat keeps open, on screen or not. */
export function chatPanelIds(all: ChatPanels): string[] {
  return Object.values(all).flatMap(({ panels }) =>
    panels.flatMap((panel) => [
      panel.id,
      ...(panel.tabs ?? []).map((entry) => entry.id),
    ]),
  )
}

/** Pages that belong to a chat but may come from a worker released before it
    could say so (`CHAT_PAGES` in the ADE worker). Both lists can go once the
    ADE no longer runs beside a `browser` or an `ide` without `belongsTo`. */
const CHAT_PAGES_BEFORE_BELONGS_TO = new Set(['browser', 'ide'])

/** Whether `screen` is every chat's: the console's own pages, and every
    worker page that does not say otherwise (`PageRegistration.belongsTo`). */
export function isSharedScreen(screen: TabScreen): boolean {
  const pageId = extPageIdForScreen(screen)
  if (pageId === null) return true
  const belongsTo = getExtPage(pageId)?.belongsTo
  return belongsTo
    ? belongsTo === 'workspace'
    : !CHAT_PAGES_BEFORE_BELONGS_TO.has(pageId)
}

/** Give a drawn pane to `chatId`, or to every chat (`null`). */
export function withPaneChat(
  tab: WorkspaceTab,
  paneId: string,
  chatId: string | null,
): WorkspaceTab {
  const screen = tab.screens[tabPaneIds(tab).indexOf(paneId)] ?? null
  if (screen === null || isChatScreen(screen)) return tab
  if ((tab.paneChats?.[paneId] ?? null) === chatId) return tab
  const { [paneId]: _previous, ...others } = tab.paneChats ?? {}
  return {
    ...tab,
    paneChats: chatId === null ? others : { ...others, [paneId]: chatId },
  }
}

/**
 * The column of `tab` that shows `screen` for `chatId`: the chat's own panel,
 * else one every chat shares. Another chat's panel is never it.
 */
export function columnForChat(
  tab: WorkspaceTab,
  screen: TabScreen,
  chatId: string | null,
): number {
  const paneIds = tabPaneIds(tab)
  const find = (owner: string | undefined) =>
    paneIds.findIndex(
      (paneId, index) =>
        tab.screens[index] === screen && tab.paneChats?.[paneId] === owner,
    )
  const own = chatId === null ? -1 : find(chatId)
  return own >= 0 ? own : find(undefined)
}
