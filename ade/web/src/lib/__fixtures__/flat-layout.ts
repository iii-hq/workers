// Frozen layout codec from f9fc8cf6b3. These are the original parser and
// online/offline writers, with exports for the test. Keep this fixture
// independent of changes to the console's tab format.
import type { ConfigTransform } from '@/hooks/lib/serialized-config-writer'
import type { WorkspaceLayoutValue } from '@/lib/workspace-layout'
import {
  CHAT_SCREEN,
  defaultTabs,
  isChatScreen,
  isValidScreen,
  liveChatDrafts,
  MAX_COLUMNS,
  parseActiveTabId,
  parseChatDrafts,
  resolveActiveTab,
  screenForExtPage,
  tabColumns,
  type WorkspaceLayoutDocument,
  type WorkspaceState,
  type WorkspaceTab,
  withActiveTabId,
  withChatDrafts,
} from '@/lib/workspace-tabs'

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

const LOCAL_KEY = 'iii-workspace-tabs'
type LocalState = WorkspaceState

export type WorkspaceTransform = (state: LocalState) => LocalState

function workspaceState(layout: WorkspaceLayoutValue): LocalState {
  const parsedTabs = parseWorkspaceTabs(layout)
  const tabs = parsedTabs.length > 0 ? parsedTabs : defaultTabs()
  const activeTabId = resolveActiveTab(tabs, parseActiveTabId(layout)).id
  return { tabs, activeTabId, chatDrafts: parseChatDrafts(layout) }
}

/** Lift a transform onto the raw layout document; the pointer is re-stamped only when it moved. */
export function workspaceLayoutTransform(
  update: WorkspaceTransform,
  now: () => number = Date.now,
): ConfigTransform {
  return (layout) => {
    const current = workspaceState(layout)
    const next = update(current)
    // A transform that doesn't speak of the drafts (most build a fresh state) keeps them; only a draft whose column
    // is no longer shown is dropped.
    const drafts = liveChatDrafts(
      next.chatDrafts ?? current.chatDrafts ?? {},
      next.tabs,
    )
    const kept = parseChatDrafts(layout)
    const tabsOnly = withWorkspaceTabs(layout, next.tabs)
    // Rewritten only when they changed: a layout that never had a draft keeps no empty key.
    const withTabs =
      JSON.stringify(drafts) === JSON.stringify(kept)
        ? tabsOnly
        : withChatDrafts(tabsOnly, drafts)
    if (parseActiveTabId(layout) === next.activeTabId) return withTabs
    return withActiveTabId(withTabs, next.activeTabId, 'browser', now())
  }
}

export function loadLocal(): LocalState {
  const fallback: LocalState = {
    tabs: defaultTabs(),
    activeTabId: defaultTabs()[0].id,
  }
  if (typeof window === 'undefined') return fallback
  try {
    const raw = window.localStorage.getItem(LOCAL_KEY)
    if (!raw) return fallback
    const parsed = JSON.parse(raw) as Record<string, unknown>
    const tabs = parseWorkspaceTabs(parsed)
    if (tabs.length === 0) return fallback
    const activeTabId = parseActiveTabId(parsed)
    return { tabs, activeTabId: resolveActiveTab(tabs, activeTabId).id }
  } catch {
    return fallback
  }
}

export function persistLocal(state: LocalState): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(
      LOCAL_KEY,
      JSON.stringify({ tabs: state.tabs, activeTabId: state.activeTabId }),
    )
  } catch {
    // best-effort
  }
}
