/**
 * Server-persisted workspace tabs (see `lib/workspace-tabs.ts` for the
 * model). Tabs live in the ADE worker's layout store
 * (`<data_dir>/workspace.json`, read and written through
 * `ade::workspace::get` / `set` — `lib/workspace-layout.ts`), so the
 * layout follows the engine. The ADE worker calls `ade::workspace::on-changed`
 * after every write and the query re-reads on the ring, so a tab created in
 * another browser (or opened by an agent or an injected page through
 * `ade::workspace::open`) shows up here at once, without a reload. The
 * ADE worker also rings each new observer once when it is accepted, which
 * catches this tab up after its first read and after each reconnect. The strip polls only
 * until that first ring proves the observer active, and returning to the tab
 * re-reads a stale copy.
 *
 * Every mutation applies OPTIMISTICALLY to the `['workspaceLayout']` cache
 * first (the strip must react to a close/create/rename in the same frame as
 * the click), then writes through the serialized read-modify-write funnel;
 * the next read reconciles with whatever the server actually stored.
 *
 * When the ADE worker's store is unreachable (an older worker without
 * the functions, engine down), tabs degrade to localStorage so the strip
 * keeps working offline.
 */

import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { ConfigTransform } from '@/hooks/lib/serialized-config-writer'
import {
  WORKSPACE_LAYOUT_QUERY_KEY,
  workspaceLayoutWriter,
} from '@/hooks/lib/workspace-layout-writer'
import { usePageOwners } from '@/hooks/use-page-owners'
import {
  publishChatDraftSeeds,
  registerChatDraftRetirer,
} from '@/lib/chat-draft-seeds'
import {
  type ChatPanels,
  chatHasScreen,
  chatPanelIds,
  parseChatPanels,
  type ShownChats,
  withChatPanels,
  withPaneChat,
  withPanelOpened,
} from '@/lib/chat-panels'
import {
  chatBeside,
  inChatView,
  projectTab,
  withPanelClosed,
} from '@/lib/chat-panels-view'
import {
  askingChatIn,
  chatsShown,
  useChatsOnScreenVersion,
} from '@/lib/chats-on-screen'
import {
  type ClosedPages,
  type ClosedPagesActions,
  pagesElsewhere,
  parseClosedPages,
  withClosedPages,
  withPageBack,
} from '@/lib/closed-pages'
import { getIiiClient } from '@/lib/iii-client'
import {
  findPaneTab,
  withPaneTabActivated,
  withPaneTabClosed,
  withPaneTabMoved,
  withScreenInPaneTabs,
} from '@/lib/pane-tabs'
import { forgetDeliveredContexts } from '@/lib/panel-context'
import { moveItem } from '@/lib/reorder'
import { useSessionPartOf } from '@/lib/session-parents'
import { canCreateTab, DEFAULT_TAB_LIMIT } from '@/lib/tab-limit'
import {
  type TracesAsks,
  tracesAsksOf,
  withoutTracesAsk,
} from '@/lib/traces-ask'
import type { WorkspaceLayoutValue } from '@/lib/workspace-layout'
import {
  adjacentTabId,
  defaultTabs,
  isChatScreen,
  isUnfollowedFunctionActivation,
  type LocalActivation,
  liveChatDrafts,
  newPaneId,
  newTabId,
  type OpenDirection,
  parseActivation,
  parseActiveTabId,
  parseChatDrafts,
  parseWorkspaceTabs,
  resolveActiveTab,
  resolvePointer,
  type ScreenPlacement,
  sessionIdForChatScreen,
  shouldFlushPendingWrite,
  swappedPlacement,
  type TabScreen,
  tabColumns,
  tabPaneIds,
  type WorkspaceLayoutSource,
  type WorkspaceState,
  type WorkspaceTab,
  withActiveTabId,
  withChatDrafts,
  withColumnAdded,
  withOnlyPane,
  withPaneMoved,
  withPaneRemoved,
  withPaneSplit,
  withScreenDetached,
  withTabClosed,
  withTabSizes,
  withWorkspaceScreenOpened,
  withWorkspaceTabs,
  workspaceLayoutSource,
} from '@/lib/workspace-tabs'

const LOCAL_KEY = 'iii-workspace-tabs'
const SESSION_ACTIVE_KEY = 'iii-workspace-active'
const POINTER_WRITE_DELAY_MS = 150
/** Per-tab handler observing `ade::workspace::on-changed`; `client.on` appends
 *  `::<browserId>`. The `iii::` prefix keeps the rings out of user-function
 *  telemetry. */
const WORKSPACE_CHANGED_FN = 'iii::console::workspace_changed'
/** Backoff cap for observing the ring again after a failed client bootstrap. */
const RING_RETRY_MAX_MS = 30_000

type LocalState = WorkspaceState

export type WorkspaceTransform = (state: LocalState) => LocalState

function workspaceState(layout: WorkspaceLayoutValue): LocalState {
  const parsedTabs = parseWorkspaceTabs(layout)
  const tabs = parsedTabs.length > 0 ? parsedTabs : defaultTabs()
  const activeTabId = resolveActiveTab(tabs, parseActiveTabId(layout)).id
  return {
    tabs,
    activeTabId,
    chatDrafts: parseChatDrafts(layout),
    chatPanels: parseChatPanels(layout),
    closedPages: parseClosedPages(layout),
  }
}

/** `state` with `screen` swapped into tab `tabId` (see `swappedPlacement`), or `null` when nothing is swapped. */
function withSwapIn(
  state: LocalState,
  tabId: string,
  screen: TabScreen,
  placement: ScreenPlacement,
): LocalState | null {
  const tab = state.tabs.find((candidate) => candidate.id === tabId)
  const swapped = tab ? swappedPlacement(tab, screen, placement) : null
  if (!tab || !swapped) return null
  return {
    ...state,
    tabs: state.tabs.map((candidate) =>
      candidate.id === tab.id ? swapped.tab : candidate,
    ),
  }
}

/** An unsent draft opened in a column keeps its seed with the layout (`ScreenPlacement.draft`). */
function withDraftSeed(
  state: LocalState,
  screen: TabScreen,
  placement: ScreenPlacement,
): LocalState {
  const sessionId = sessionIdForChatScreen(screen)
  if (!placement.draft || !sessionId) return state
  return {
    ...state,
    chatDrafts: { ...(state.chatDrafts ?? {}), [sessionId]: placement.draft },
  }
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
    const withDrafts =
      JSON.stringify(drafts) === JSON.stringify(kept)
        ? tabsOnly
        : withChatDrafts(tabsOnly, drafts)
    const panels = next.chatPanels ?? current.chatPanels
    const withPanels =
      panels === current.chatPanels || panels === undefined
        ? withDrafts
        : withChatPanels(withDrafts, panels)
    const closed = next.closedPages ?? current.closedPages
    const withTabs =
      closed === current.closedPages || closed === undefined
        ? withPanels
        : withClosedPages(withPanels, closed)
    if (parseActiveTabId(layout) === next.activeTabId) return withTabs
    return withActiveTabId(withTabs, next.activeTabId, 'browser', now())
  }
}

function loadSessionActivation(): LocalActivation | null {
  if (typeof window === 'undefined') return null
  try {
    const raw = window.sessionStorage.getItem(SESSION_ACTIVE_KEY)
    if (!raw) return null
    const parsed = JSON.parse(raw) as Partial<LocalActivation>
    if (typeof parsed.tabId !== 'string' || parsed.tabId.length === 0) {
      return null
    }
    return {
      tabId: parsed.tabId,
      at: typeof parsed.at === 'number' ? parsed.at : 0,
      ...(typeof parsed.followed === 'number'
        ? { followed: parsed.followed }
        : {}),
    }
  } catch {
    return null
  }
}

function persistSessionActivation(activation: LocalActivation): void {
  if (typeof window === 'undefined') return
  try {
    window.sessionStorage.setItem(
      SESSION_ACTIVE_KEY,
      JSON.stringify(activation),
    )
  } catch {
    // best-effort
  }
}

/** Open `screen` for a chat that is not on screen. One every chat shares is
    beside that chat already. */
function withPageForChat(
  state: LocalState,
  chatId: string,
  screen: TabScreen,
  paneId: string,
  side?: OpenDirection,
): LocalState {
  const all = state.chatPanels ?? {}
  const shared = state.tabs.some((tab) => findPaneTab(tab, screen) !== null)
  if (shared && !chatHasScreen(all, chatId, screen)) return state
  return {
    ...state,
    chatPanels: withPanelOpened(all, chatId, screen, paneId, side),
  }
}

/** Keep a newly inserted pane's identity stable across optimistic replays. */
function stabilizeAddedPane(
  before: WorkspaceTab[],
  after: WorkspaceTab[],
  stablePaneId: { current: string | null },
): WorkspaceTab[] {
  const beforeById = new Map(before.map((tab) => [tab.id, tab]))
  return after.map((tab) => {
    const previous = beforeById.get(tab.id)
    if (!previous || tabColumns(tab) !== tabColumns(previous) + 1) return tab

    const previousIds = new Set(tabPaneIds(previous))
    const nextIds = tabPaneIds(tab)
    const addedIndex = nextIds.findIndex((id) => !previousIds.has(id))
    if (addedIndex < 0) return tab

    stablePaneId.current ??= nextIds[addedIndex]
    if (nextIds[addedIndex] === stablePaneId.current) return tab
    nextIds[addedIndex] = stablePaneId.current
    return { ...tab, paneIds: nextIds }
  })
}

/**
 * Apply requested widths to the tab a screen was just placed in. A reused
 * screen changes no tab, and its widths stay the operator's.
 */
function withPlacedSizes(
  before: WorkspaceTab[],
  after: WorkspaceTab[],
  placedTabId: string,
  sizes: readonly number[] | undefined,
): WorkspaceTab[] {
  if (!sizes) return after
  return after.map((tab) =>
    tab.id === placedTabId && !before.includes(tab)
      ? withTabSizes(tab, sizes)
      : tab,
  )
}

function loadLocal(): LocalState {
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
    return {
      tabs,
      activeTabId: resolveActiveTab(tabs, activeTabId).id,
      chatPanels: parseChatPanels(parsed),
      closedPages: parseClosedPages(parsed),
    }
  } catch {
    return fallback
  }
}

function persistLocal(state: LocalState): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(
      LOCAL_KEY,
      JSON.stringify({
        tabs: state.tabs,
        activeTabId: state.activeTabId,
        chatPanels: state.chatPanels,
        chatClosedPages: state.closedPages,
      }),
    )
  } catch {
    // best-effort
  }
}

export interface UseWorkspaceTabsReturn {
  /** `pending` until the first server answer; then `server`, or `local`
      while the layout store is unreachable and `tabs` is the localStorage
      copy. Flips `local` to `server` once a later read succeeds (re-read
      every 5 s while there is no server copy). */
  layoutSource: WorkspaceLayoutSource
  /** The tabs as this browser draws them: their own columns plus the panels
      of the chats shown in them (`lib/chat-panels.ts`). */
  tabs: WorkspaceTab[]
  /** Every pane and pane tab a chat keeps open, on screen or not. */
  chatPaneIds: readonly string[]
  panelsFollowChat: boolean
  activeTabId: string
  activeTab: WorkspaceTab
  activateTab: (id: string) => void
  /** The configured ceiling on open tabs (`tabs.limit` in the console
      configuration entry; `DEFAULT_TAB_LIMIT` when it says nothing). */
  tabLimit: number
  /** Whether `createTab` would open one: false at the limit, where every
      new-tab control disables. Tabs above a lowered limit stay as they are. */
  canCreateTab: boolean
  /** New tab with the chosen column count and (optionally) screens. A
      no-op at the limit. */
  createTab: (opts: { columns: 1 | 2; screens?: TabScreen[] }) => void
  closeTab: (id: string) => void
  renameTab: (id: string, name: string) => void
  /** Activate the next (`1`) or previous (`-1`) tab, wrapping around. */
  activateAdjacent: (steps: 1 | -1) => void
  /** Move the tab at `from` to position `to` (indexes into `tabs`). */
  reorderTab: (from: number, to: number) => void
  /** Attach (or replace) the screen a tab column shows. */
  attachScreen: (id: string, column: number, screen: TabScreen) => void
  /** Blank a column's screen (column stays, shows the attach affordance). */
  detachScreen: (id: string, column: number) => void
  /** Grow the tab by one column on that side (up to the safety ceiling):
      at the tab's edge, or right beside `beside.paneId` (taking half its
      width), empty or showing `beside.screen`. */
  addColumn: (id: string, side: 'left' | 'right', beside?: SplitTarget) => void
  /** Drop one pane by stable identity (the last one never goes). */
  removeColumn: (id: string, paneId: string) => void
  /** Drop every pane of the tab but `paneId`, which then fills it. */
  keepOnlyPane: (id: string, paneId: string) => void
  /** Move one pane to another pane's position inside a tab. */
  reorderPanel: (id: string, paneId: string, targetPaneId: string) => void
  /** Persist drag-to-resize column fractions (index-aligned). */
  resizeColumns: (id: string, sizes: number[]) => void
  /** Reuse an existing screen or place it beside chat without replacing panes. */
  openScreen: (screen: TabScreen, placement?: ScreenPlacement) => void
  /** Open relative to a specific tab without stealing a later tab selection. */
  openScreenInTab: (
    id: string,
    screen: TabScreen,
    placement?: ScreenPlacement,
  ) => void
  /** Bring one of a pane's tabs to the front. */
  activatePaneTab: (id: string, paneId: string, paneTabId: string) => void
  /** Close one of a pane's tabs; its nearest neighbour comes to the front.
      The pane's last tab is the pane itself: close that through the pane. */
  closePaneTab: (id: string, paneId: string, paneTabId: string) => void
  /** Move one of a pane's tabs from `from` to `to` (indexes into its tabs). */
  movePaneTab: (id: string, paneId: string, from: number, to: number) => void
  /** Give what a pane shows to one chat, or to every chat (`null`). */
  givePaneToChat: (id: string, paneId: string, chatId: string | null) => void
  /** Close a chat's pane whichever chat is on screen. `beside` is the chat it
      stood beside: another one's is closed there, and stays its own. */
  closeChatPane: (
    paneId: string,
    tabIds?: readonly string[],
    beside?: string,
  ) => void
  /** Pages closed beside a chat that its sub-agents still have open. */
  closedPages: ClosedPagesActions
  /** The filters agents have for their conversations' own Traces. */
  tracesAsks: TracesAsks
}

/** The pane a split starts from, and what the new column shows. */
export interface SplitTarget {
  paneId: string
  /** Absent or null: an empty column with the attach affordance. */
  screen?: TabScreen | null
  /** The chat it is opened for (`lib/chats-on-screen.ts`). */
  forChat?: string | null
}

export interface UseWorkspaceTabsOptions {
  /** Open-tab ceiling; the caller reads it from configuration (`useTabLimit`). */
  tabLimit?: number
  /** Pages that stay whichever chat is on screen (`PageRegistration.belongsTo`). */
  isSharedScreen?: (screen: TabScreen) => boolean
  /** Panels opened from a chat belong to it (`tabs.follow_chat`). Off, every
      chat shows the same panels. */
  panelsFollowChat?: boolean
}

const EVERY_SCREEN_SHARED = () => true
const NO_PANELS: ChatPanels = {}
const NOTHING_CLOSED: ClosedPages = {}

export function useWorkspaceTabs({
  tabLimit = DEFAULT_TAB_LIMIT,
  isSharedScreen = EVERY_SCREEN_SHARED,
  panelsFollowChat = true,
}: UseWorkspaceTabsOptions = {}): UseWorkspaceTabsReturn {
  const qc = useQueryClient()
  const writer = workspaceLayoutWriter(qc)

  // Re-read on the ring below (and when the tab regains focus), never on a
  // timer: every layout write rings, so a missing server copy simply waits
  // for the first one.
  const { data, isFetched } = useQuery<WorkspaceLayoutValue | null>({
    queryKey: WORKSPACE_LAYOUT_QUERY_KEY,
    queryFn: () => writer.readForQuery(),
    staleTime: 3_000,
    refetchOnWindowFocus: true,
    retry: 1,
  })
  // The drafts the layout keeps for its columns, for a chat column that has to bring one back.
  useEffect(() => {
    publishChatDraftSeeds(parseChatDrafts(data ?? {}))
  }, [data])
  // Sent or deleted: the draft's seed leaves the layout (see `retireChatDraftSeed`).
  const persistRef = useRef<((update: WorkspaceTransform) => void) | null>(null)
  useEffect(() => {
    registerChatDraftRetirer((sessionId) =>
      persistRef.current?.((state) => {
        if (!state.chatDrafts?.[sessionId]) return state
        const { [sessionId]: _retired, ...rest } = state.chatDrafts
        return { ...state, chatDrafts: rest }
      }),
    )
    return () => registerChatDraftRetirer(null)
  }, [])

  // Rung after every layout write, this tab's own included: an injected page
  // (learn-iii) opens a screen over the bus, not through `persist`. Invalidate,
  // never set the pushed state. A read issued while local writes are pending
  // keeps the optimistic value (`readForQuery`), so the ring re-reads once the
  // queue has settled; writes queued after the ring rebase on the server copy.
  useEffect(() => {
    let cancelled = false
    let retry: number | undefined
    let offHandler: (() => void) | undefined
    let offObserver: (() => void) | undefined
    const ring = () => {
      void writer
        .whenIdle()
        .then(() =>
          qc.invalidateQueries({ queryKey: WORKSPACE_LAYOUT_QUERY_KEY }),
        )
    }
    const bind = async (attempt: number) => {
      try {
        const client = await getIiiClient()
        if (cancelled) return
        offHandler = client.on(WORKSPACE_CHANGED_FN, ring)
        offObserver = client.observe(
          'ade::workspace::on-changed',
          `${WORKSPACE_CHANGED_FN}::${client.browserId}`,
        )
      } catch {
        offObserver?.()
        offHandler?.()
        offObserver = undefined
        offHandler = undefined
        // The client bootstrap can fail and later succeed (the layout query
        // retries on its own); keep trying, re-reading on focus meanwhile.
        if (cancelled) return
        retry = window.setTimeout(
          () => void bind(attempt + 1),
          Math.min(RING_RETRY_MAX_MS, 1_000 * 2 ** attempt),
        )
      }
    }
    void bind(0)
    return () => {
      cancelled = true
      window.clearTimeout(retry)
      offObserver?.()
      offHandler?.()
    }
  }, [qc, writer])
  const available = data !== null && data !== undefined
  const layoutSource = workspaceLayoutSource(isFetched, available)

  const [local, setLocal] = useState<LocalState>(loadLocal)

  // This browser tab's own selection (sessionStorage); see resolvePointer.
  const [localChoice, setLocalChoice] = useState<LocalActivation | null>(
    loadSessionActivation,
  )
  const choose = useCallback((id: string, followed?: number) => {
    setLocalChoice((current) => {
      const activation: LocalActivation = {
        tabId: id,
        at: Date.now(),
        followed: followed ?? current?.followed,
      }
      persistSessionActivation(activation)
      return activation
    })
  }, [])

  const stored = useMemo<LocalState>(
    () => (data ? workspaceState(data) : local),
    [data, local],
  )
  const chatPanels = stored.chatPanels ?? NO_PANELS
  const closedPages = stored.closedPages ?? NOTHING_CLOSED
  const chatPaneIds = useMemo(() => chatPanelIds(chatPanels), [chatPanels])
  // Not from this browser's own copy: it may still have one that was answered.
  const tracesByChat = useMemo(
    () => (layoutSource === 'server' ? tracesAsksOf(chatPanels) : {}),
    [chatPanels, layoutSource],
  )
  const chatsVersion = useChatsOnScreenVersion()
  const partOf = useSessionPartOf()
  // biome-ignore lint/correctness/useExhaustiveDependencies: the version says a chat column shows another chat.
  const shown = useMemo<ShownChats>(
    () => (panelsFollowChat ? chatsShown(stored.tabs) : {}),
    [stored.tabs, chatsVersion, panelsFollowChat],
  )
  const tabs = useMemo(
    () =>
      stored.tabs.map((tab) =>
        projectTab(
          tab,
          chatPanels,
          shown[tab.id],
          partOf,
          undefined,
          closedPages,
        ),
      ),
    [stored.tabs, chatPanels, shown, partOf, closedPages],
  )
  const latestRef = useRef({
    shown,
    isSharedScreen,
    panelsFollowChat,
    partOf,
  })
  latestRef.current = {
    shown,
    isSharedScreen,
    panelsFollowChat,
    partOf,
  }

  const serverActivation = available ? parseActivation(data) : undefined
  const pointer = available
    ? resolvePointer(localChoice, serverActivation)
    : (localChoice?.tabId ?? local.activeTabId)
  // Following an agent's activation becomes this browser's own choice, so a
  // later click elsewhere cannot bounce it back.
  useEffect(() => {
    if (!available) return
    if (!isUnfollowedFunctionActivation(localChoice, serverActivation)) return
    if (serverActivation) choose(serverActivation.tabId, serverActivation.at)
  }, [available, localChoice, serverActivation, choose])
  // No pointer (or one at a tab another browser closed) lands on the
  // chat+traces tab, falling back to the first tab.
  const activeTab = resolveActiveTab(tabs, pointer)
  const activeTabId = activeTab.id

  // A write fired before the first server answer arrives (a keyboard
  // shortcut, a worker's panel-open) must not be lost when `tabs` flips from
  // the local copy to the server layout. Pre-hydration transforms are
  // composed and replayed through the server path once hydrated — composed,
  // because each is a delta rather than a full snapshot.
  // Built again on replay: the server's panes, and the chats in them, are only
  // known then.
  const pendingWriteRef = useRef<(() => WorkspaceTransform)[]>([])

  const tabsRef = useRef(tabs)
  tabsRef.current = tabs
  const activeTabIdRef = useRef(activeTabId)
  activeTabIdRef.current = activeTabId
  const askingIn = useCallback(
    (tabId: string) =>
      askingChatIn(tabsRef.current.find((tab) => tab.id === tabId)),
    [],
  )

  const write = useCallback(
    (build: () => WorkspaceTransform) => {
      const update = build()
      if (layoutSource === 'pending') {
        pendingWriteRef.current.push(build)
        setLocal((current) => update(current))
        return
      }
      if (available) {
        // Optimistic: the strip reflects the change in this frame; the
        // serialized server writes rebase it behind the UI.
        const optimistic = writer.enqueue(
          workspaceLayoutTransform(update),
          data ?? {},
        )
        qc.setQueryData(WORKSPACE_LAYOUT_QUERY_KEY, optimistic)
      } else {
        setLocal((current) => {
          const next = update(current)
          persistLocal(next)
          return next
        })
      }
    },
    [available, data, layoutSource, qc, writer],
  )

  usePageOwners(data ?? null, (change) => {
    const next = writer.enqueue(change, data ?? {})
    qc.setQueryData(WORKSPACE_LAYOUT_QUERY_KEY, next)
  })

  useEffect(() => {
    const pending = pendingWriteRef.current
    if (!shouldFlushPendingWrite(layoutSource, pending.length > 0)) return
    pendingWriteRef.current = []
    // The pages opened so far mount again, in the server's panes.
    forgetDeliveredContexts()
    write(() => {
      const updates = pending.map((build) => build())
      return (state) => updates.reduce((next, update) => update(next), state)
    })
  }, [layoutSource, write])

  // Every edit is made on the tabs as this browser draws them right now, and
  // each panel is stored with the chat it belongs to.
  const inView = useCallback(
    (
      update: WorkspaceTransform,
      asking: string | null,
      // An open for the asking chat reuses only what that chat has.
      opening?: TabScreen,
    ): WorkspaceTransform => {
      const { shown, isSharedScreen, partOf } = latestRef.current
      return inChatView(update, {
        shown,
        asking,
        isShared: isSharedScreen,
        partOf,
        opening:
          opening && asking ? { chatId: asking, screen: opening } : undefined,
      })
    },
    [],
  )
  const persist = useCallback(
    (update: WorkspaceTransform) => {
      const asking = askingIn(activeTabIdRef.current)
      write(() => inView(update, asking ?? askingIn(activeTabIdRef.current)))
    },
    [askingIn, inView, write],
  )
  persistRef.current = persist

  // The pointer write trails key repeats: only the last activation in a burst
  // reaches the layout store.
  const pointerWriteRef = useRef<number | null>(null)
  useEffect(
    () => () => {
      if (pointerWriteRef.current !== null)
        window.clearTimeout(pointerWriteRef.current)
    },
    [],
  )
  const activateTab = useCallback(
    (id: string) => {
      choose(id)
      if (pointerWriteRef.current !== null)
        window.clearTimeout(pointerWriteRef.current)
      pointerWriteRef.current = window.setTimeout(() => {
        pointerWriteRef.current = null
        persist((state) =>
          state.tabs.some((tab) => tab.id === id)
            ? { ...state, activeTabId: id }
            : state,
        )
      }, POINTER_WRITE_DELAY_MS)
    },
    [choose, persist],
  )

  const activateAdjacent = useCallback(
    (steps: 1 | -1) => {
      const id = adjacentTabId(tabs, activeTabId, steps)
      if (id) activateTab(id)
    },
    [activateTab, activeTabId, tabs],
  )

  const canCreate = canCreateTab(tabs.length, tabLimit)

  const createTab = useCallback(
    (opts: { columns: 1 | 2; screens?: TabScreen[] }) => {
      // Refused at the limit — and refused again inside the transform, so a
      // write that lands on a strip another browser just filled stays a
      // no-op instead of opening tab limit+1.
      if (!canCreate) return
      const screens = (opts.screens ?? []).slice(0, opts.columns)
      const tab: WorkspaceTab = {
        id: newTabId(),
        columns: opts.columns,
        screens,
      }
      choose(tab.id)
      persist((state) => {
        if (state.tabs.some((existing) => existing.id === tab.id)) {
          return { ...state, activeTabId: tab.id }
        }
        if (!canCreateTab(state.tabs.length, tabLimit)) return state
        return { tabs: [...state.tabs, tab], activeTabId: tab.id }
      })
    },
    [canCreate, choose, persist, tabLimit],
  )

  const closeTab = useCallback(
    (id: string) => {
      if (tabs.length <= 1) return
      const preview = withTabClosed({ tabs, activeTabId }, id)
      if (preview.activeTabId !== activeTabId) choose(preview.activeTabId)
      persist((state) => withTabClosed(state, id))
    },
    [choose, persist, tabs, activeTabId],
  )

  const renameTab = useCallback(
    (id: string, name: string) => {
      const trimmed = name.trim()
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) => {
          if (tab.id !== id) return tab
          const { name: _prev, ...rest } = tab
          return trimmed ? { ...rest, name: trimmed } : rest
        }),
      }))
    },
    [persist],
  )

  const reorderTab = useCallback(
    (from: number, to: number) => {
      if (from === to) return
      const movingId = tabs[from]?.id
      const targetId = tabs[to]?.id
      if (!movingId || !targetId) return

      persist((state) => {
        const currentFrom = state.tabs.findIndex((tab) => tab.id === movingId)
        const currentTo = state.tabs.findIndex((tab) => tab.id === targetId)
        if (currentFrom < 0 || currentTo < 0 || currentFrom === currentTo) {
          return state
        }
        return {
          ...state,
          tabs: moveItem(state.tabs, currentFrom, currentTo),
        }
      })
    },
    [persist, tabs],
  )

  const attachScreen = useCallback(
    (id: string, column: number, screen: TabScreen) => {
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) => {
          if (tab.id !== id) return tab
          const columns = tabColumns(tab)
          const screens: (TabScreen | null)[] = Array.from(
            { length: columns },
            (_, i) => tab.screens[i] ?? null,
          )
          if (column < 0 || column >= columns) return tab
          screens[column] = screen
          return { ...tab, columns, screens }
        }),
      }))
    },
    [persist],
  )

  const detachScreen = useCallback(
    (id: string, column: number) => {
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) =>
          tab.id === id ? withScreenDetached(tab, column) : tab,
        ),
      }))
    },
    [persist],
  )

  const addColumn = useCallback(
    (id: string, side: 'left' | 'right', beside?: SplitTarget) => {
      const stablePaneId = { current: null as string | null }
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) => {
          if (tab.id !== id) return tab
          if (beside) {
            return stabilizeAddedPane(
              [tab],
              [
                withPaneSplit(
                  tab,
                  beside.paneId,
                  side,
                  beside.screen ?? null,
                  undefined,
                  beside.forChat,
                ),
              ],
              stablePaneId,
            )[0]
          }
          const next = withColumnAdded(tab, side)
          if (next === tab) return tab
          const paneIds = tabPaneIds(next)
          const addedIndex = side === 'left' ? 0 : paneIds.length - 1
          stablePaneId.current ??= paneIds[addedIndex]
          paneIds[addedIndex] = stablePaneId.current
          return { ...next, paneIds }
        }),
      }))
    },
    [persist],
  )

  const keepOnlyPane = useCallback(
    (id: string, paneId: string) => {
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) =>
          tab.id === id ? withOnlyPane(tab, paneId) : tab,
        ),
      }))
    },
    [persist],
  )

  const removeColumn = useCallback(
    (id: string, paneId: string) => {
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) => {
          if (tab.id !== id) return tab
          return withPaneRemoved(tab, paneId)
        }),
      }))
    },
    [persist],
  )

  const reorderPanel = useCallback(
    (id: string, paneId: string, targetPaneId: string) => {
      if (paneId === targetPaneId) return
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) =>
          tab.id === id ? withPaneMoved(tab, paneId, targetPaneId) : tab,
        ),
      }))
    },
    [persist],
  )

  const resizeColumns = useCallback(
    (id: string, sizes: number[]) => {
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) =>
          tab.id === id && sizes.length === tabColumns(tab)
            ? { ...tab, sizes }
            : tab,
        ),
      }))
    },
    [persist],
  )

  /**
   * Build an open in tab `tabId` for the chat that asks: `asked.forChat`, else
   * the one used last. A chat's page joins that chat's panels, on screen or
   * not; any other page lands beside the chat, as a column of the tab.
   */
  const openFor = useCallback(
    (
      tabId: string,
      screen: TabScreen,
      asked: ScreenPlacement,
      paneId: string,
      place: (placement: ScreenPlacement) => WorkspaceTransform,
    ): (() => WorkspaceTransform) => {
      const { forChat, ...plain } = asked
      const known = forChat ?? askingIn(tabId)
      return () => {
        const { shown, isSharedScreen, panelsFollowChat } = latestRef.current
        const chatId = known ?? askingIn(tabId)
        if (!panelsFollowChat || !chatId) return inView(place(plain), null)
        const column = shown[tabId]?.find((chat) => chat.chatId === chatId)
        const own = !isChatScreen(screen) && !isSharedScreen(screen)
        if (own && !column)
          return (state) =>
            withPageForChat(state, chatId, screen, paneId, plain.direction)
        const tab = tabsRef.current.find((candidate) => candidate.id === tabId)
        const chatScreen =
          tab && column && tab.screens[tabPaneIds(tab).indexOf(column.paneId)]
        return inView(
          place({
            ...plain,
            // Beside the chat that asks, where several are side by side. A
            // chat is opened wherever it already is.
            relativeTo:
              plain.relativeTo ??
              (isChatScreen(screen) ? undefined : (chatScreen ?? undefined)),
            ...(own ? { forChat: chatId } : {}),
          }),
          chatId,
          screen,
        )
      }
    },
    [askingIn, inView],
  )

  const openScreen = useCallback(
    (screen: TabScreen, asked: ScreenPlacement = {}) => {
      const newScreenTabId = newTabId()
      const newPaneTabId = newPaneId()
      const stablePaneId = { current: null as string | null }
      // The tab this browser shows, which may not be the layout's shared pointer: a swap happens where the caller is.
      const requestTabId = activeTabId
      const place =
        (placement: ScreenPlacement): WorkspaceTransform =>
        (state) => {
          const target = state.tabs.some((tab) => tab.id === requestTabId)
            ? requestTabId
            : state.activeTabId
          const swapped = withSwapIn(state, target, screen, placement)
          if (swapped) return withDraftSeed(swapped, screen, placement)
          // A page opened from a chat joins the pane beside it as a tab, and
          // one already behind a tab comes to the front.
          const tabbed = withScreenInPaneTabs(
            state.tabs,
            target,
            screen,
            placement,
            () => newPaneTabId,
          )
          if (tabbed) return { ...state, ...tabbed }
          const next = withWorkspaceScreenOpened(
            state.tabs,
            target,
            screen,
            () => newScreenTabId,
            undefined,
            placement.relativeTo,
            placement.direction,
          )
          return withDraftSeed(
            {
              ...state,
              ...next,
              tabs: withPlacedSizes(
                state.tabs,
                stabilizeAddedPane(state.tabs, next.tabs, stablePaneId),
                next.activeTabId,
                placement.sizes,
              ),
            },
            screen,
            placement,
          )
        }
      const open = openFor(requestTabId, screen, asked, newPaneTabId, place)
      const preview = open()({ ...stored, activeTabId })
      if (preview.activeTabId !== activeTabId) choose(preview.activeTabId)
      write(open)
    },
    [activeTabId, choose, openFor, stored, write],
  )

  const openScreenInTab = useCallback(
    (id: string, screen: TabScreen, asked: ScreenPlacement = {}) => {
      const newScreenTabId = newTabId()
      const newPaneTabId = newPaneId()
      const stablePaneId = { current: null as string | null }
      const place =
        (placement: ScreenPlacement): WorkspaceTransform =>
        (state) => {
          const requestedTabExists = state.tabs.some((tab) => tab.id === id)
          // A queued request lands in the tab it was made in, with the same swap and draft rules as `openScreen`.
          const swapped = withSwapIn(
            state,
            requestedTabExists ? id : state.activeTabId,
            screen,
            placement,
          )
          if (swapped) return withDraftSeed(swapped, screen, placement)
          const tabbed = withScreenInPaneTabs(
            state.tabs,
            requestedTabExists ? id : state.activeTabId,
            screen,
            placement,
            () => newPaneTabId,
          )
          if (tabbed)
            return {
              ...state,
              tabs: tabbed.tabs,
              activeTabId: requestedTabExists
                ? state.activeTabId
                : tabbed.activeTabId,
            }
          const next = withWorkspaceScreenOpened(
            state.tabs,
            requestedTabExists ? id : state.activeTabId,
            screen,
            () => newScreenTabId,
            undefined,
            placement.relativeTo,
            placement.direction,
          )
          return withDraftSeed(
            {
              ...state,
              tabs: withPlacedSizes(
                state.tabs,
                stabilizeAddedPane(state.tabs, next.tabs, stablePaneId),
                next.activeTabId,
                placement.sizes,
              ),
              activeTabId: requestedTabExists
                ? state.activeTabId
                : next.activeTabId,
            },
            screen,
            placement,
          )
        }
      write(openFor(id, screen, asked, newPaneTabId, place))
    },
    [openFor, write],
  )

  const editTab = useCallback(
    (id: string, edit: (tab: WorkspaceTab) => WorkspaceTab) => {
      persist((state) => ({
        ...state,
        tabs: state.tabs.map((tab) => (tab.id === id ? edit(tab) : tab)),
      }))
    },
    [persist],
  )

  const activatePaneTab = useCallback(
    (id: string, paneId: string, paneTabId: string) =>
      editTab(id, (tab) => withPaneTabActivated(tab, paneId, paneTabId)),
    [editTab],
  )

  const closePaneTab = useCallback(
    (id: string, paneId: string, paneTabId: string) =>
      editTab(id, (tab) => withPaneTabClosed(tab, paneId, paneTabId) ?? tab),
    [editTab],
  )

  const movePaneTab = useCallback(
    (id: string, paneId: string, from: number, to: number) =>
      editTab(id, (tab) => withPaneTabMoved(tab, paneId, from, to)),
    [editTab],
  )

  const closeChatPane = useCallback(
    (paneId: string, tabIds?: readonly string[], beside?: string) =>
      write(
        () => (state) =>
          withPanelClosed(
            state,
            paneId,
            tabIds,
            beside,
            latestRef.current.partOf,
          ),
      ),
    [write],
  )

  const dropTracesAsk = useCallback(
    (chatId: string, id: string) =>
      write(() => (state) => ({
        ...state,
        chatPanels: withoutTracesAsk(state.chatPanels ?? {}, chatId, id),
      })),
    [write],
  )
  const tracesAsks = useMemo(
    () => ({ byChat: tracesByChat, drop: dropTracesAsk }),
    [tracesByChat, dropTracesAsk],
  )

  const closedPagesActions = useMemo(
    (): ClosedPagesActions => ({
      elsewhere: (chatId) =>
        pagesElsewhere(
          chatId,
          closedPages,
          chatPanels,
          (id) => chatBeside(id, shown[activeTabId] ?? [], partOf)?.chatId,
          partOf,
        ),
      bringBack: (chatId, page) =>
        write(() => (state) => ({
          ...state,
          closedPages: withPageBack(state.closedPages ?? {}, chatId, page),
        })),
    }),
    [activeTabId, chatPanels, closedPages, partOf, shown, write],
  )

  const givePaneToChat = useCallback(
    (id: string, paneId: string, chatId: string | null) =>
      editTab(id, (tab) => withPaneChat(tab, paneId, chatId)),
    [editTab],
  )

  return {
    layoutSource,
    tabs,
    chatPaneIds,
    panelsFollowChat,
    activeTabId,
    activeTab,
    activateTab,
    tabLimit,
    canCreateTab: canCreate,
    createTab,
    closeTab,
    renameTab,
    activateAdjacent,
    reorderTab,
    attachScreen,
    detachScreen,
    addColumn,
    removeColumn,
    keepOnlyPane,
    reorderPanel,
    resizeColumns,
    openScreen,
    openScreenInTab,
    activatePaneTab,
    closePaneTab,
    movePaneTab,
    givePaneToChat,
    closeChatPane,
    closedPages: closedPagesActions,
    tracesAsks,
  }
}
