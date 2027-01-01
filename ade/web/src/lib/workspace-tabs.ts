/**
 * Workspace tabs — the header's closable tab strip. Each tab shows one or
 * more SCREENS; a screen is any routed page (`traces`,
 * `workers`, …), a worker-injected page (`ext:<page-id>`), or the chat
 * view (`chat`).
 *
 * Tabs are server-persisted by the ADE worker in
 * `<data_dir>/workspace.json` (`lib/workspace-layout.ts`) as one flat
 * document — `tabs` plus the active pointer `activeTabId` and its
 * provenance — following the same read-modify-write convention as the
 * traces saved views, so the layout follows the engine: every browser
 * pointing at this engine sees the same tabs. It is ephemeral state and is
 * deliberately kept out of the committed `console` configuration entry.
 */

import {
  routeFromHash,
  standaloneRouteFromHash,
  type View,
} from '@/hooks/use-hash-route'
import type { ChatPanels } from '@/lib/chat-panels'
import type { ClosedPages } from '@/lib/closed-pages'
import { moveItem } from '@/lib/reorder'

/** `chat`, `chat:<session-id>`, a routed view, or `ext:<page-id>`. */
export type TabScreen = string

/**
 * The persisted layout document, as stored and served by the ADE worker
 * (`ade::workspace::get` / `set`). Parsers below read `tabs`,
 * `activeTabId`, `activatedAt` and `activatedBy` out of it; writers keep
 * every other key untouched.
 */
export type WorkspaceLayoutDocument = Record<string, unknown>

export const CHAT_SCREEN: TabScreen = 'chat'
const CHAT_SESSION_SCREEN_PREFIX = `${CHAT_SCREEN}:`

/** Whether a screen is the generic chat or a chat pinned to one session. */
export function isChatScreen(screen: TabScreen): boolean {
  return screen === CHAT_SCREEN || sessionIdForChatScreen(screen) !== null
}

/** Persisted screen identity for a chat pinned to `sessionId`. */
export function chatSessionScreen(sessionId: string): TabScreen {
  const normalized = sessionId.trim()
  if (normalized.length === 0) {
    throw new Error('chat session screen requires a non-empty session id')
  }
  return `${CHAT_SESSION_SCREEN_PREFIX}${normalized}`
}

/**
 * Read the session suffix after the first `chat:` prefix. Session ids may
 * themselves contain colons, so the remainder is deliberately left intact.
 */
export function sessionIdForChatScreen(screen: TabScreen): string | null {
  if (!screen.startsWith(CHAT_SESSION_SCREEN_PREFIX)) return null
  const sessionId = screen.slice(CHAT_SESSION_SCREEN_PREFIX.length)
  return sessionId.length > 0 ? sessionId : null
}

/** Defensive persistence ceiling; the UI no longer has a three-panel cap. */
export const MAX_COLUMNS = 64

export interface WorkspaceTab {
  id: string
  /** Optional custom name; the default label derives from the screens. */
  name?: string
  /**
   * Column count (1..MAX_COLUMNS). Absent on tabs saved before columns
   * existed — resolve through `tabColumns`, which falls back to the
   * screen count.
   */
  columns?: number
  /**
   * The screen each column shows, index-aligned with the columns. A `null`
   * (or missing) entry is an empty column — the pane renders an attach
   * affordance instead of a page.
   */
  screens: (TabScreen | null)[]
  /**
   * Stable identities for the pane frames, index-aligned with `columns`.
   * Older configurations omit them; `tabPaneIds` supplies deterministic
   * fallbacks until the next structural edit persists explicit ids.
   */
  paneIds?: string[]
  /**
   * Column width fractions (drag-to-resize), index-aligned with the
   * columns. Absent or mismatched = equal widths; normalized through
   * `tabSizes`.
   */
  sizes?: number[]
  /**
   * Browser-style tabs kept open in a pane behind the screen it shows, by
   * stable pane id (`lib/pane-tabs.ts`). Absent = each pane shows its one
   * screen. Read through `paneTabsOf`, never directly: a list only counts
   * while it still holds its pane's screen.
   */
  paneTabs?: Record<string, { id: string; screen: TabScreen }[]>
  /**
   * The chat a pane belongs to, by pane id, on a tab as a browser draws it
   * (`lib/chat-panels.ts`). A pane without an entry is every chat's. Never
   * stored with the tab.
   */
  paneChats?: Record<string, string>
}

/** Effective column count: the explicit choice, else the screen count. */
export function tabColumns(tab: WorkspaceTab): number {
  const explicit = tab.columns
  if (typeof explicit === 'number' && Number.isInteger(explicit)) {
    return Math.min(MAX_COLUMNS, Math.max(1, explicit))
  }
  return Math.min(MAX_COLUMNS, Math.max(1, tab.screens.length))
}

/** Narrowest a column can be dragged/normalized to, as a fraction. */
export const MIN_COLUMN_FRACTION = 0.12

/** Narrowest a column of `columns` can be: with many, an equal share is less
    than the normal minimum. */
export function minColumnFraction(columns: number): number {
  return Math.min(MIN_COLUMN_FRACTION, 1 / (columns * 2))
}

/**
 * Normalized column fractions (summing to 1, one per column). Stored
 * sizes are honored when they line up with the column count and are all
 * positive finite numbers; anything else falls back to equal widths.
 */
export function tabSizes(tab: WorkspaceTab): number[] {
  const columns = tabColumns(tab)
  const stored = tab.sizes
  if (
    Array.isArray(stored) &&
    stored.length === columns &&
    stored.every((s) => typeof s === 'number' && Number.isFinite(s) && s > 0)
  ) {
    const total = stored.reduce((sum, s) => sum + s, 0)
    return stored.map((s) => s / total)
  }
  return Array.from({ length: columns }, () => 1 / columns)
}

/** Stable pane-frame ids, including a backwards-compatible legacy fallback. */
export function tabPaneIds(tab: WorkspaceTab): string[] {
  const columns = tabColumns(tab)
  const stored = tab.paneIds
  if (isUsablePaneIdList(tab, stored)) {
    return [...stored]
  }
  return Array.from(
    { length: columns },
    (_, index) => `${tab.id}:pane:${index}`,
  )
}

export function newPaneId(): string {
  if (
    typeof crypto !== 'undefined' &&
    typeof crypto.randomUUID === 'function'
  ) {
    return `pane-${crypto.randomUUID()}`
  }
  return `pane-${Math.random().toString(36).slice(2, 10)}`
}

/**
 * Grow the tab by one column on the chosen side (no-op at MAX_COLUMNS).
 * The new column arrives empty at `1/(n+1)` width; existing columns keep
 * their ratios inside the remaining space.
 */
export function withColumnAdded(
  tab: WorkspaceTab,
  side: 'left' | 'right',
  makePaneId: () => string = newPaneId,
): WorkspaceTab {
  const columns = tabColumns(tab)
  if (columns >= MAX_COLUMNS) return tab
  const screens: (TabScreen | null)[] = Array.from(
    { length: columns },
    (_, i) => tab.screens[i] ?? null,
  )
  const sizes = tabSizes(tab)
  const paneIds = tabPaneIds(tab)
  const newFraction = 1 / (columns + 1)
  const scaled = sizes.map((s) => s * (1 - newFraction))
  if (side === 'left') {
    screens.unshift(null)
    scaled.unshift(newFraction)
    paneIds.unshift(makePaneId())
  } else {
    screens.push(null)
    scaled.push(newFraction)
    paneIds.push(makePaneId())
  }
  return {
    ...tab,
    columns: columns + 1,
    screens,
    paneIds,
    sizes: scaled,
  }
}

/** Which side of the anchor column a new column lands on. */
export type OpenDirection = 'left' | 'right'

/**
 * The screens a tab shows to one chat: its own panels' and those every chat
 * shares. The same page open for the chat next to it does not count.
 */
export function screensForChat(
  tab: WorkspaceTab,
  chatId: string | null | undefined,
): (TabScreen | null)[] {
  const paneIds = tabPaneIds(tab)
  return paneIds.flatMap((paneId, index) => {
    const owner = tab.paneChats?.[paneId]
    return owner === undefined || owner === chatId
      ? [tab.screens[index] ?? null]
      : []
  })
}

/**
 * Split one pane: a new column right beside it on `side`, empty or showing
 * `screen`. The new column takes half of that pane's width, so every other
 * pane keeps its own. A screen headed for a side whose neighbour is an empty
 * column fills that column instead. A screen the tab already shows (to
 * `forChat`, where chats have their own panels), a pane that is not there, or a full tab leaves the tab as it is.
 */
export function withPaneSplit(
  tab: WorkspaceTab,
  paneId: string,
  side: OpenDirection,
  screen: TabScreen | null = null,
  makePaneId: () => string = newPaneId,
  forChat: string | null = null,
): WorkspaceTab {
  const columns = tabColumns(tab)
  const paneIds = tabPaneIds(tab)
  const index = paneIds.indexOf(paneId)
  if (index < 0) return tab
  const screens: (TabScreen | null)[] = Array.from(
    { length: columns },
    (_, i) => tab.screens[i] ?? null,
  )
  if (screen !== null) {
    if (screensForChat(tab, forChat).includes(screen)) return tab
    const neighbour = side === 'right' ? index + 1 : index - 1
    if (neighbour >= 0 && neighbour < columns && screens[neighbour] === null) {
      screens[neighbour] = screen
      return { ...tab, columns, screens }
    }
  }
  if (columns >= MAX_COLUMNS) return tab
  const sizes = tabSizes(tab)
  const half = sizes[index] / 2
  sizes[index] = half
  const insertAt = side === 'right' ? index + 1 : index
  screens.splice(insertAt, 0, screen)
  paneIds.splice(insertAt, 0, makePaneId())
  sizes.splice(insertAt, 0, half)
  return { ...tab, columns: columns + 1, screens, paneIds, sizes }
}

/**
 * Every column but one gone: the pane `paneId` fills the tab on its own.
 * A tab that is already one column, or has no such pane, stays as it is.
 */
export function withOnlyPane(tab: WorkspaceTab, paneId: string): WorkspaceTab {
  const paneIds = tabPaneIds(tab)
  const index = paneIds.indexOf(paneId)
  if (index < 0 || paneIds.length <= 1) return tab
  return {
    ...tab,
    columns: 1,
    screens: [tab.screens[index] ?? null],
    paneIds: [paneId],
    sizes: [1],
  }
}

/** Where an opened screen lands, and the widths of the tab it lands in. */
export interface ScreenPlacement {
  /** Screen the new column goes beside; defaults to chat. */
  relativeTo?: TabScreen
  direction?: OpenDirection
  /** One positive number per column of the tab after placement. */
  sizes?: readonly number[]
  /**
   * A screen this one takes the place of, in the tab on screen: the caller's own earlier screen (a worker page's
   * side chat swapping one conversation for the next). Absent there, the screen is placed as usual.
   */
  replaces?: TabScreen
  /**
   * The column directly on `direction`'s side of `relativeTo` takes the screen when it shows a session chat
   * (`chat:<id>`): a page's side chat is the chat beside it, wherever the layout came from (another browser, a
   * reload). The workspace's own chat column (`chat`) is never taken.
   */
  reuseBeside?: boolean
  /** The screen is an unsent chat draft (`chat:<id>`): kept with the layout so a reload or another browser opens it. */
  draft?: ChatDraftSeed
  /** The chat this screen will belong to (`lib/chat-panels.ts`): it joins that chat's own panel, never a shared one. */
  forChat?: string
}

/** What an unsent chat draft opened in a column starts with. */
export interface ChatDraftSeed {
  title?: string
  text: string
}

const CHAT_DRAFTS_KEY = 'chatDrafts'

/** The draft seeds the layout keeps, by session id (malformed entries dropped). */
export function parseChatDrafts(
  layout: WorkspaceLayoutDocument,
): Record<string, ChatDraftSeed> {
  const raw = layout[CHAT_DRAFTS_KEY]
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {}
  const drafts: Record<string, ChatDraftSeed> = {}
  for (const [id, value] of Object.entries(raw as Record<string, unknown>)) {
    if (!value || typeof value !== 'object') continue
    const { title, text } = value as { title?: unknown; text?: unknown }
    if (typeof text !== 'string') continue
    drafts[id] = typeof title === 'string' ? { title, text } : { text }
  }
  return drafts
}

/** Only the seeds a tab still shows: a draft's column closed or swapped takes its seed with it. */
export function liveChatDrafts(
  drafts: Record<string, ChatDraftSeed>,
  tabs: readonly WorkspaceTab[],
): Record<string, ChatDraftSeed> {
  const shown = new Set(
    tabs
      .flatMap((tab) => tab.screens)
      .map((screen) => (screen ? sessionIdForChatScreen(screen) : null)),
  )
  return Object.fromEntries(
    Object.entries(drafts).filter(([id]) => shown.has(id)),
  )
}

export function withChatDrafts(
  layout: WorkspaceLayoutDocument,
  drafts: Record<string, ChatDraftSeed>,
): WorkspaceLayoutDocument {
  return withLayout(layout, { [CHAT_DRAFTS_KEY]: drafts })
}

/**
 * The tab after a placement that swaps a column (`reuseBeside` / `replaces`), and the pane that swap replaces;
 * `null` when the placement swaps nothing in `tab` (it opens a column instead).
 */
export function swappedPlacement(
  tab: WorkspaceTab,
  screen: TabScreen,
  placement: ScreenPlacement,
  makePaneId: () => string = newPaneId,
): { tab: WorkspaceTab; replacedPaneId: string } | null {
  const swap = (from: TabScreen | null, next: WorkspaceTab | null) => {
    if (!from || !next) return null
    const at = tab.screens.indexOf(from)
    const replacedPaneId = tabPaneIds(tab)[at]
    return replacedPaneId ? { tab: next, replacedPaneId } : null
  }
  if (placement.reuseBeside && placement.relativeTo) {
    const direction = placement.direction ?? 'right'
    const at = tab.screens.indexOf(placement.relativeTo)
    const beside =
      at < 0
        ? null
        : (tab.screens[direction === 'right' ? at + 1 : at - 1] ?? null)
    const swapped = swap(
      beside,
      withAdjacentChatSwapped(
        tab,
        placement.relativeTo,
        direction,
        screen,
        makePaneId,
      ),
    )
    if (swapped) return swapped
  }
  if (placement.replaces) {
    const swapped = swap(
      placement.replaces,
      withScreenSwapped(tab, placement.replaces, screen, makePaneId),
    )
    if (swapped) return swapped
  }
  return null
}

/**
 * Put `screen` in the column directly on `direction`'s side of `anchor` when that column shows a session chat.
 * `null` when there is no such column (or the tab already shows `screen`).
 */
export function withAdjacentChatSwapped(
  tab: WorkspaceTab,
  anchor: TabScreen,
  direction: OpenDirection,
  screen: TabScreen,
  makePaneId: () => string = newPaneId,
): WorkspaceTab | null {
  const at = tab.screens.indexOf(anchor)
  if (at < 0) return null
  const beside = tab.screens[direction === 'right' ? at + 1 : at - 1]
  if (!beside || sessionIdForChatScreen(beside) === null) return null
  return withScreenSwapped(tab, beside, screen, makePaneId)
}

/**
 * `sizes` as the tab's column widths, normalized by their sum. Anything but
 * one finite positive number per column leaves the tab as it is.
 */
export function withTabSizes(
  tab: WorkspaceTab,
  sizes: readonly number[] | undefined,
): WorkspaceTab {
  if (!sizes || sizes.length !== tabColumns(tab)) return tab
  const total = sizes.reduce((sum, size) => sum + size, 0)
  const normalized = sizes.map((size) => size / total)
  const valid = (size: number) => Number.isFinite(size) && size > 0
  if (!sizes.every(valid) || !normalized.every(valid)) return tab
  return { ...tab, sizes: normalized }
}

/** The column showing `anchor`; the generic chat also stands for any chat. */
export function anchorColumn(
  screens: readonly (TabScreen | null)[],
  anchor: TabScreen,
): number {
  const exact = screens.indexOf(anchor)
  if (exact >= 0 || anchor !== CHAT_SCREEN) return exact
  return screens.findIndex(
    (candidate) => candidate !== null && isChatScreen(candidate),
  )
}

/**
 * Place `screen` in an existing empty column or insert a new column beside
 * `anchor`, on the `direction` side. Returns `null` only when the tab is full
 * and has no empty column. Existing screens are never replaced.
 */
export function withScreenOpenedBeside(
  tab: WorkspaceTab,
  screen: TabScreen,
  anchor: TabScreen = CHAT_SCREEN,
  makePaneId: () => string = newPaneId,
  direction: OpenDirection = 'right',
): WorkspaceTab | null {
  const columns = tabColumns(tab)
  const screens: (TabScreen | null)[] = Array.from(
    { length: columns },
    (_, i) => tab.screens[i] ?? null,
  )
  if (screens.includes(screen)) return tab

  const anchorIndex = anchorColumn(screens, anchor)
  // An empty column next to the anchor, on the asked-for side, before any
  // other empty one: the caller said where it wants this.
  const besideAnchor = direction === 'right' ? anchorIndex + 1 : anchorIndex - 1
  const adjacentEmpty =
    anchorIndex >= 0 && besideAnchor >= 0 && screens[besideAnchor] === null
      ? besideAnchor
      : -1
  const emptyIndex = adjacentEmpty >= 0 ? adjacentEmpty : screens.indexOf(null)
  if (emptyIndex >= 0) {
    screens[emptyIndex] = screen
    return { ...tab, columns, screens }
  }
  if (columns >= MAX_COLUMNS) return null

  // No anchor mounted: the screen still has to go somewhere, and the end is
  // the one place that displaces nothing.
  const insertAt =
    anchorIndex < 0
      ? columns
      : direction === 'right'
        ? anchorIndex + 1
        : anchorIndex
  screens.splice(insertAt, 0, screen)
  const paneIds = tabPaneIds(tab)
  paneIds.splice(insertAt, 0, makePaneId())
  const newFraction = 1 / (columns + 1)
  const sizes = tabSizes(tab).map((size) => size * (1 - newFraction))
  sizes.splice(insertAt, 0, newFraction)
  return { ...tab, columns: columns + 1, screens, paneIds, sizes }
}

/**
 * Put `screen` in the column showing `from` (a fresh pane there, so the new screen mounts clean). `null` when the
 * tab does not show `from`, or already shows `screen` (reused as it is).
 */
export function withScreenSwapped(
  tab: WorkspaceTab,
  from: TabScreen,
  screen: TabScreen,
  makePaneId: () => string = newPaneId,
): WorkspaceTab | null {
  const columns = tabColumns(tab)
  const screens: (TabScreen | null)[] = Array.from(
    { length: columns },
    (_, i) => tab.screens[i] ?? null,
  )
  const at = screens.indexOf(from)
  if (at < 0 || screens.includes(screen)) return null
  screens[at] = screen
  const paneIds = tabPaneIds(tab)
  paneIds[at] = makePaneId()
  return { ...tab, columns, screens, paneIds }
}

/**
 * Blank one column's screen (the column stays, showing the attach
 * affordance) — the single-column arm of a pane's ✕: the last column
 * never goes, so closing its screen detaches instead.
 */
export function withScreenDetached(
  tab: WorkspaceTab,
  column: number,
): WorkspaceTab {
  const columns = tabColumns(tab)
  if (column < 0 || column >= columns) return tab
  const screens: (TabScreen | null)[] = Array.from(
    { length: columns },
    (_, i) => tab.screens[i] ?? null,
  )
  if (screens[column] === null) return tab
  screens[column] = null
  return { ...tab, columns, screens }
}

/** Drop one column (no-op for the last one); the rest re-normalize. */
export function withColumnRemoved(
  tab: WorkspaceTab,
  column: number,
): WorkspaceTab {
  const columns = tabColumns(tab)
  if (columns <= 1 || column < 0 || column >= columns) return tab
  const screens = Array.from(
    { length: columns },
    (_, i) => tab.screens[i] ?? null,
  ).filter((_, i) => i !== column)
  const remaining = tabSizes(tab).filter((_, i) => i !== column)
  const paneIds = tabPaneIds(tab).filter((_, i) => i !== column)
  const total = remaining.reduce((sum, s) => sum + s, 0)
  return {
    ...tab,
    columns: columns - 1,
    screens,
    paneIds,
    sizes: remaining.map((s) => s / total),
  }
}

/** Drop the pane that currently owns `paneId`, regardless of its position. */
export function withPaneRemoved(
  tab: WorkspaceTab,
  paneId: string,
): WorkspaceTab {
  return withColumnRemoved(tab, tabPaneIds(tab).indexOf(paneId))
}

/**
 * Move one pane to another pane's position. Every index-aligned part of the
 * pane moves with it: its screen, stable identity, and stored width.
 */
export function withPaneMoved(
  tab: WorkspaceTab,
  paneId: string,
  targetPaneId: string,
): WorkspaceTab {
  const paneIds = tabPaneIds(tab)
  const from = paneIds.indexOf(paneId)
  const to = paneIds.indexOf(targetPaneId)
  if (from < 0 || to < 0 || from === to) return tab

  const columns = tabColumns(tab)
  const screens = Array.from(
    { length: columns },
    (_, index) => tab.screens[index] ?? null,
  )
  return {
    ...tab,
    columns,
    screens: moveItem(screens, from, to),
    paneIds: moveItem(paneIds, from, to),
    sizes: moveItem(tabSizes(tab), from, to),
  }
}

export const EXT_SCREEN_PREFIX = 'ext:'

/**
 * First-party screens whose page migrated to injected UI, mapped to the
 * worker's page id. Persisted tabs saved before the migration rewrite
 * through this map.
 */
const MIGRATED_SCREENS: Record<string, string> = {
  tower: 'control-plane',
  'ext:tower': 'control-plane',
  worktrees: 'worktree',
  memory: 'memory',
  browser: 'browser',
  github: 'github',
  // The ide worker's page was `shell` until its UI/configuration rename.
  'ext:shell': 'ide',
  // The catalog's Observers page was `triggers` before 0.26.
  'ext:triggers': 'observers',
}

/** A column of its own for the IDE's side chat, saved by an unreleased
    build; read back as the chat (`parseWorkspaceTabs`). */
const RETIRED_SIDE_CHAT_SCREEN = 'side-chat'

/** Configuration is deliberately NOT here: console settings open as an
    overlay page, never as a workspace-tab screen. Per-worker pages
    (worktrees, memory, browser, github) are injected UI — they attach as
    `ext:<page-id>` screens, not first-party routes. */
const ROUTED_SCREENS: readonly View[] = ['traces', 'workers']

export function isRoutedScreen(screen: TabScreen): screen is View {
  return (ROUTED_SCREENS as readonly string[]).includes(screen)
}

export function extPageIdForScreen(screen: TabScreen): string | null {
  return screen.startsWith(EXT_SCREEN_PREFIX)
    ? screen.slice(EXT_SCREEN_PREFIX.length)
    : null
}

export function screenForExtPage(pageId: string): TabScreen {
  return `${EXT_SCREEN_PREFIX}${pageId}`
}

/**
 * The screen a routed view resolves to; `null` for configuration, an
 * overlay page rather than a tab screen.
 */
export function screenForView(view: View): TabScreen | null {
  return view === 'configuration' ? null : view
}

/**
 * The screen a deep link names (`#/workers`), or `null` for the bare hash,
 * settings, the standalone routes (`#/traces`, `#/worker/…` — those boot
 * their own shell, main.tsx) and anything unknown. A deep link is a one-shot
 * command — App opens the screen and drops the hash — never state: the tab
 * store is the only memory of what is open.
 */
export function deepLinkScreen(hash: string): TabScreen | null {
  if (hash === '' || hash === '#' || hash === '#/') return null
  if (standaloneRouteFromHash(hash) !== null) return null
  const view = routeFromHash(hash)
  return view === null ? null : screenForView(view)
}

export const isValidScreen = (s: unknown): s is TabScreen =>
  typeof s === 'string' &&
  (isChatScreen(s) ||
    isRoutedScreen(s) ||
    (s.startsWith(EXT_SCREEN_PREFIX) && s.length > EXT_SCREEN_PREFIX.length))

function isValidPaneIdList(value: unknown): value is string[] {
  return (
    Array.isArray(value) &&
    value.length <= MAX_COLUMNS &&
    value.every((id) => typeof id === 'string' && id.length > 0)
  )
}

function isUsablePaneIdList(
  tab: WorkspaceTab,
  value: unknown,
): value is string[] {
  return (
    isValidPaneIdList(value) &&
    value.length === tabColumns(tab) &&
    new Set(value).size === value.length
  )
}

function isValidTab(v: unknown): v is WorkspaceTab {
  if (!v || typeof v !== 'object') return false
  const tab = v as WorkspaceTab
  return (
    typeof tab.id === 'string' &&
    tab.id.length > 0 &&
    Array.isArray(tab.screens) &&
    tab.screens.length <= MAX_COLUMNS &&
    tab.screens.every((s) => s === null || isValidScreen(s)) &&
    (tab.name === undefined || typeof tab.name === 'string') &&
    (tab.columns === undefined ||
      (Number.isInteger(tab.columns) &&
        (tab.columns as number) >= 1 &&
        (tab.columns as number) <= MAX_COLUMNS)) &&
    (tab.sizes === undefined ||
      (Array.isArray(tab.sizes) &&
        tab.sizes.length <= MAX_COLUMNS &&
        tab.sizes.every(
          (s) => typeof s === 'number' && Number.isFinite(s) && s > 0,
        ))) &&
    (tab.paneIds === undefined || isValidPaneIdList(tab.paneIds))
  )
}

/** A fresh workspace: the classic chat-beside-traces layout, one tab. */
export function defaultTabs(): WorkspaceTab[] {
  return [{ id: 'tab-home', columns: 2, screens: [CHAT_SCREEN, 'traces'] }]
}

/**
 * The classic chat-beside-traces tab — the one the strip lands on when no
 * active pointer is recorded (or the recorded one no longer exists).
 */
export function isDefaultLayoutTab(tab: WorkspaceTab): boolean {
  return tab.screens[0] === CHAT_SCREEN && tab.screens[1] === 'traces'
}

/** `activeTab` resolution: the pointer's tab, else chat+traces, else first. */
export function resolveActiveTab(
  tabs: WorkspaceTab[],
  pointer: string | undefined,
): WorkspaceTab {
  return (
    tabs.find((t) => t.id === pointer) ??
    tabs.find(isDefaultLayoutTab) ??
    tabs[0]
  )
}

/** Parse `tabs` out of the raw layout document. */
export function parseWorkspaceTabs(
  layout: WorkspaceLayoutDocument,
): WorkspaceTab[] {
  const tabs = layout.tabs
  if (!Array.isArray(tabs)) return []
  // Migration: 'configuration' was a tab screen before it became an
  // overlay page — blank those columns instead of dropping whole tabs.
  // The per-worker pages were first-party screens before they moved to
  // injected UI — rewrite them to their `ext:<page-id>` form.
  const sanitized = tabs.map((t) => {
    if (
      !t ||
      typeof t !== 'object' ||
      !Array.isArray((t as WorkspaceTab).screens)
    )
      return t
    const tab = t as WorkspaceTab
    const { paneIds, ...tabWithoutPaneIds } = tab
    const showsChat = tab.screens.some(
      (s) => typeof s === 'string' && isChatScreen(s),
    )
    return {
      ...tabWithoutPaneIds,
      ...(isUsablePaneIdList(tab, paneIds) ? { paneIds } : {}),
      screens: tab.screens.map((s) => {
        if (s === 'configuration') return null
        // The IDE's separate side chat became the chat itself: its column
        // shows the chat, or the attach affordance when the tab has one.
        if (s === RETIRED_SIDE_CHAT_SCREEN)
          return showsChat ? null : CHAT_SCREEN
        if (typeof s === 'string' && s in MIGRATED_SCREENS)
          return screenForExtPage(MIGRATED_SCREENS[s])
        return s
      }),
    }
  })
  return sanitized.filter(isValidTab)
}

/** Parse `activeTabId`; `undefined` = no pointer recorded. */
export function parseActiveTabId(
  layout: WorkspaceLayoutDocument,
): string | undefined {
  const id = layout.activeTabId
  return typeof id === 'string' && id.length > 0 ? id : undefined
}

/** Patch the document, keeping every key this module does not model. */
function withLayout(
  layout: WorkspaceLayoutDocument,
  patch: WorkspaceLayoutDocument,
): WorkspaceLayoutDocument {
  return { ...layout, ...patch }
}

export function withWorkspaceTabs(
  layout: WorkspaceLayoutDocument,
  tabs: WorkspaceTab[],
): WorkspaceLayoutDocument {
  return withLayout(layout, { tabs })
}

/** Who last moved the server pointer, and when. */
export type ActivationSource = 'browser' | 'function'

export interface Activation {
  tabId: string
  /** Epoch milliseconds; 0 for pointers written before the field existed. */
  at: number
  by: ActivationSource
}

/** Stamp the server pointer with who moved it and when. */
export function withActiveTabId(
  layout: WorkspaceLayoutDocument,
  id: string,
  by: ActivationSource = 'browser',
  at: number = Date.now(),
): WorkspaceLayoutDocument {
  return withLayout(layout, {
    activeTabId: id,
    activatedAt: at,
    activatedBy: by,
  })
}

/** Parse the server pointer with its provenance; `undefined` = no pointer. */
export function parseActivation(
  layout: WorkspaceLayoutDocument,
): Activation | undefined {
  const tabId = parseActiveTabId(layout)
  if (!tabId) return undefined
  const at = layout.activatedAt
  const by = layout.activatedBy
  return {
    tabId,
    at: typeof at === 'number' && Number.isFinite(at) ? at : 0,
    by: by === 'function' ? 'function' : 'browser',
  }
}

/** This browser's own last activation, kept per browser tab. */
export interface LocalActivation {
  tabId: string
  at: number
  /** The `activatedAt` of the last function activation this browser followed. */
  followed?: number
}

/**
 * A function activation this browser has not followed yet wins (compared by
 * identity, never across clocks); otherwise the local choice, else the server
 * pointer. Another browser's click never switches this one.
 */
export function resolvePointer(
  local: LocalActivation | null,
  server: Activation | undefined,
): string | undefined {
  if (isUnfollowedFunctionActivation(local, server)) {
    return server?.tabId
  }
  return local?.tabId ?? server?.tabId
}

export function isUnfollowedFunctionActivation(
  local: LocalActivation | null,
  server: Activation | undefined,
): boolean {
  return (
    server !== undefined &&
    server.by === 'function' &&
    server.at > 0 &&
    server.at !== local?.followed
  )
}

export interface WorkspaceState {
  tabs: WorkspaceTab[]
  activeTabId: string
  /** Unsent chat drafts shown in a column, by session id (see `ScreenPlacement.draft`). */
  chatDrafts?: Record<string, ChatDraftSeed>
  /** The panels each chat keeps open, by chat id (`lib/chat-panels.ts`). */
  chatPanels?: ChatPanels
  /** Pages closed beside a chat that its sub-agents keep (`lib/closed-pages.ts`). */
  closedPages?: ClosedPages
}

/** Closing the active tab lands on its right neighbour, else the left; the last tab never closes. */
export function withTabClosed(
  state: WorkspaceState,
  id: string,
): WorkspaceState {
  const index = state.tabs.findIndex((tab) => tab.id === id)
  if (index < 0 || state.tabs.length <= 1) return state
  const remaining = state.tabs.filter((tab) => tab.id !== id)
  if (state.activeTabId !== id)
    return { tabs: remaining, activeTabId: state.activeTabId }
  const neighbour = state.tabs[index + 1] ?? state.tabs[index - 1]
  return { tabs: remaining, activeTabId: neighbour.id }
}

/** The tab `steps` positions away from the active one, wrapping around. */
export function adjacentTabId(
  tabs: WorkspaceTab[],
  activeTabId: string,
  steps: 1 | -1,
): string | undefined {
  if (tabs.length < 2) return undefined
  const index = tabs.findIndex((tab) => tab.id === activeTabId)
  if (index < 0) return tabs[0]?.id
  return tabs[(index + steps + tabs.length) % tabs.length]?.id
}

/** Where the tabs in hand come from: `pending` until the first server
    answer, `server` while the ADE worker's layout store is readable,
    `local` when it is not (the localStorage copy). */
export type WorkspaceLayoutSource = 'pending' | 'server' | 'local'

/** A queued pre-hydration write should replay once the layout source is no
    longer `pending` (server hydrated, or known unavailable) and something is
    actually queued. */
export function shouldFlushPendingWrite(
  source: WorkspaceLayoutSource,
  hasPending: boolean,
): boolean {
  return source !== 'pending' && hasPending
}

export function workspaceLayoutSource(
  fetched: boolean,
  available: boolean,
): WorkspaceLayoutSource {
  if (available) return 'server'
  return fetched ? 'local' : 'pending'
}

export function newTabId(): string {
  if (
    typeof crypto !== 'undefined' &&
    typeof crypto.randomUUID === 'function'
  ) {
    return `tab-${crypto.randomUUID()}`
  }
  return `tab-${Math.random().toString(36).slice(2, 10)}`
}

export interface OpenWorkspaceScreenResult {
  tabs: WorkspaceTab[]
  activeTabId: string
}

/**
 * Reuse a screen wherever it is already mounted; otherwise place it beside
 * `anchor` without replacing any pane. A saturated workspace gets a fresh
 * tab. Chat targets are already complete screens, so their fallback tab does
 * not add a second, generic chat panel.
 *
 * A named anchor (anything but the generic chat) is looked for in every tab,
 * the active one first, so the screen lands beside the one its caller can
 * see; the generic chat anchor stays on the active tab. Mirrors
 * `open_screen` in the ADE worker (shared fixtures).
 */
export function withWorkspaceScreenOpened(
  tabs: WorkspaceTab[],
  activeTabId: string,
  screen: TabScreen,
  makeTabId: () => string = newTabId,
  makePaneId: () => string = newPaneId,
  anchor: TabScreen = CHAT_SCREEN,
  direction: OpenDirection = 'right',
): OpenWorkspaceScreenResult {
  const active = tabs.find((tab) => tab.id === activeTabId) ?? tabs[0]
  // Where you already are beats where it happens to be mounted: opening chat
  // from a workspace that shows chat should stay put, not send you to
  // whichever other tab was created first.
  if (active?.screens.includes(screen)) {
    return { tabs, activeTabId: active.id }
  }

  // The chat asked for beside a screen in this workspace (the IDE's ⌘L)
  // joins it here: jumping to another tab's chat would leave the screen
  // that asked for it behind.
  const besideHere =
    screen === CHAT_SCREEN &&
    anchor !== CHAT_SCREEN &&
    active?.screens.includes(anchor) === true
  const existing = besideHere
    ? undefined
    : tabs.find((tab) => tab.screens.includes(screen))
  if (existing) return { tabs, activeTabId: existing.id }

  const holdsAnchor = (tab: WorkspaceTab) =>
    anchor !== CHAT_SCREEN && tab.screens.includes(anchor)
  const target =
    anchor === CHAT_SCREEN || (active && holdsAnchor(active))
      ? active
      : (tabs.find(holdsAnchor) ?? active)
  if (target) {
    const placed = withScreenOpenedBeside(
      target,
      screen,
      anchor,
      makePaneId,
      direction,
    )
    if (placed) {
      return {
        tabs: tabs.map((tab) => (tab.id === target.id ? placed : tab)),
        activeTabId: target.id,
      }
    }
  }

  const chatTarget = isChatScreen(screen)
  const tab: WorkspaceTab = {
    id: makeTabId(),
    columns: chatTarget ? 1 : 2,
    screens: chatTarget ? [screen] : [CHAT_SCREEN, screen],
  }
  return { tabs: [...tabs, tab], activeTabId: tab.id }
}

/** Display label for one screen; ext screens resolve through the registry. */
export function screenLabel(
  screen: TabScreen,
  extPageTitles: ReadonlyMap<string, string>,
): string {
  if (isChatScreen(screen)) return CHAT_SCREEN
  const extId = extPageIdForScreen(screen)
  if (extId !== null) return extPageTitles.get(extId) ?? extId
  return screen
}

/**
 * Tab label: the custom name, else its attached screens joined with `+`,
 * else (nothing attached yet) "new tab".
 */
export function tabLabel(
  tab: WorkspaceTab,
  extPageTitles: ReadonlyMap<string, string>,
): string {
  if (tab.name?.trim()) return tab.name
  const attached = tab.screens.filter((s): s is TabScreen => s !== null)
  if (attached.length === 0) return 'new tab'
  return attached.map((s) => screenLabel(s, extPageTitles)).join(' + ')
}
