/**
 * The workspace tabs of this window (see `lib/workspace-tabs.ts` for the
 * model). Each browser tab of the console has its own, kept in the browser
 * (`lib/window-layout.ts`); a tab created, closed or resized in one window
 * never changes another.
 *
 * The ADE worker stores the layout of the window used last
 * (`<data_dir>/workspace.json`, `ade::workspace::get` / `set`,
 * `lib/workspace-layout.ts`). That window alone observes
 * `ade::workspace::on-changed` and re-reads on the ring, so what an agent or an
 * injected page opens through `ade::workspace::open` shows up there at once.
 * The ADE worker also rings each new observer once when it is accepted, which
 * catches the window up after each reconnect. A window that has no layout yet
 * waits for that ring, too. Every other window asks nothing until it is used.
 *
 * Every mutation applies OPTIMISTICALLY to the `['workspaceLayout']` cache
 * first (the strip must react to a close/create/rename in the same frame as
 * the click), then writes through the serialized read-modify-write funnel.
 *
 * When the ADE worker keeps no layout (an older worker without the functions)
 * and this browser has none either, tabs degrade to localStorage so the strip
 * keeps working offline.
 */

import { useQuery, useQueryClient } from '@tanstack/react-query'
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import type { ConfigTransform } from '@/hooks/lib/serialized-config-writer'
import {
  WORKSPACE_LAYOUT_QUERY_KEY,
  windowLayout,
  workspaceLayoutWriter,
} from '@/hooks/lib/workspace-layout-writer'
import {
  publishChatDraftSeeds,
  registerChatDraftRetirer,
} from '@/lib/chat-draft-seeds'
import { getIiiClient } from '@/lib/iii-client'
import {
  withPaneTabActivated,
  withPaneTabClosed,
  withPaneTabMoved,
  withScreenInPaneTabs,
} from '@/lib/pane-tabs'
import { moveItem } from '@/lib/reorder'
import { canCreateTab, DEFAULT_TAB_LIMIT } from '@/lib/tab-limit'
import type { WorkspaceLayoutValue } from '@/lib/workspace-layout'
import {
  adjacentTabId,
  defaultTabs,
  isUnfollowedFunctionActivation,
  type LocalActivation,
  liveChatDrafts,
  newPaneId,
  newTabId,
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
  return { tabs, activeTabId, chatDrafts: parseChatDrafts(layout) }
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
    const withTabs =
      JSON.stringify(drafts) === JSON.stringify(kept)
        ? tabsOnly
        : withChatDrafts(tabsOnly, drafts)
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
    return { tabs, activeTabId: resolveActiveTab(tabs, activeTabId).id }
  } catch {
    return fallback
  }
}

function persistLocal(state: LocalState): void {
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

export interface UseWorkspaceTabsReturn {
  /** `pending` until the first server answer; then `server`, or `local`
      while the layout store is unreachable and `tabs` is the localStorage
      copy. Flips `local` to `server` once a later read succeeds (re-read on
      the ring, and when the window comes back on screen). */
  layoutSource: WorkspaceLayoutSource
  tabs: WorkspaceTab[]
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
}

/** The pane a split starts from, and what the new column shows. */
export interface SplitTarget {
  paneId: string
  /** Absent or null: an empty column with the attach affordance. */
  screen?: TabScreen | null
}

export interface UseWorkspaceTabsOptions {
  /** Open-tab ceiling; the caller reads it from configuration (`useTabLimit`). */
  tabLimit?: number
}

export function useWorkspaceTabs({
  tabLimit = DEFAULT_TAB_LIMIT,
}: UseWorkspaceTabsOptions = {}): UseWorkspaceTabsReturn {
  const qc = useQueryClient()
  const writer = workspaceLayoutWriter(qc)
  const layout = windowLayout(qc)
  const named = useSyncExternalStore(
    layout.subscribe,
    layout.isNamed,
    layout.isNamed,
  )

  // The window's own copy is there from the first draw. It is read again only
  // on the ring below, never on a timer. A window without one also asks when it
  // comes back on screen.
  const { data, isFetched } = useQuery<WorkspaceLayoutValue | null>({
    queryKey: WORKSPACE_LAYOUT_QUERY_KEY,
    queryFn: () => writer.readForQuery(),
    initialData: () => layout.initial(),
    staleTime: Number.POSITIVE_INFINITY,
    refetchOnWindowFocus: ({ state }) => (state.data ? false : 'always'),
    retry: 1,
  })
  useEffect(() => {
    if (data) layout.keep(data)
  }, [data, layout])

  // Using this window (opening it, coming back to it, pressing or typing in
  // it) makes the stored layout this one's: agents open things here from then
  // on. It is an empty change, queued with the others.
  const hasLayout = data !== null && data !== undefined
  useEffect(() => {
    if (!hasLayout) return
    let queued = false
    let failures = 0
    let retry: number | undefined
    const use = () => {
      layout.wasUsed()
      if (queued || !(layout.canBeNamed() || layout.needsWrite())) return
      queued = true
      window.clearTimeout(retry)
      retry = undefined
      writer.enqueue((value) => value)
      void writer.whenIdle().then(() => {
        queued = false
        if (layout.isNamed() && !layout.needsWrite()) failures = 0
        else askAgain()
      })
    }
    // The engine is not there: ask again while the window is in use, or while
    // the stored layout is still this window's.
    const askAgain = () => {
      if (retry !== undefined) return
      retry = window.setTimeout(
        () => {
          retry = undefined
          layout.retryStore()
          if (layout.isNamed()) use()
          else comeBack()
        },
        Math.min(RING_RETRY_MAX_MS, 1_000 * 2 ** failures++),
      )
    }
    const comeBack = () => {
      const seen = document.visibilityState === 'visible'
      if (!(seen && document.hasFocus()) && !layout.canFollowClosed()) return
      layout.retryStore()
      // Another window may have been used while this one slept.
      if (layout.isNamed()) void writer.readForQuery().then(use, use)
      else use()
    }
    comeBack()
    // A change that could not be stored.
    const offLayout = layout.subscribe(() => {
      if (!queued && layout.needsWrite()) askAgain()
    })
    const offClosed = layout.onLastClosed(comeBack)
    window.addEventListener('focus', comeBack)
    window.addEventListener('pointerdown', use, true)
    window.addEventListener('keydown', use, true)
    document.addEventListener('visibilitychange', comeBack)
    return () => {
      window.clearTimeout(retry)
      offLayout()
      offClosed()
      window.removeEventListener('focus', comeBack)
      window.removeEventListener('pointerdown', use, true)
      window.removeEventListener('keydown', use, true)
      document.removeEventListener('visibilitychange', comeBack)
    }
  }, [hasLayout, layout, writer])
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

  // Rung after every write to the stored layout, this window's own included: an
  // injected page (learn-iii) opens a screen over the bus, not through
  // `persist`. Observed only while that layout is this window's, or while the
  // window has none: the ADE worker also rings once when it accepts an observer,
  // so a store that was not there is read as soon as it is. Invalidate, never
  // set the pushed state. A read issued while local writes are pending
  // keeps the optimistic value (`readForQuery`), so the ring re-reads once the
  // queue has settled; writes queued after the ring rebase on the server copy.
  const listens = named || !hasLayout
  useEffect(() => {
    if (!listens) return
    let cancelled = false
    let retry: number | undefined
    let offHandler: (() => void) | undefined
    let offObserver: (() => void) | undefined
    const readAgain = async () => {
      const filters = { queryKey: WORKSPACE_LAYOUT_QUERY_KEY }
      await writer.whenIdle()
      // A first read sent while the engine was away may never be answered, and
      // a new one would only wait along with it.
      if (qc.getQueryData(WORKSPACE_LAYOUT_QUERY_KEY) === undefined)
        await qc.cancelQueries(filters)
      await qc.invalidateQueries(filters)
    }
    // Answers at once: who rings never waits for this window's writes.
    const ring = () => {
      void readAgain()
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
        // The client bootstrap can fail and later succeed; keep trying.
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
  }, [listens, qc, writer])
  const available = hasLayout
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

  const serverTabs = available ? parseWorkspaceTabs(data) : []
  const tabs = available
    ? serverTabs.length > 0
      ? serverTabs
      : defaultTabs()
    : local.tabs

  const serverActivation = available ? parseActivation(data) : undefined
  // A choice from before this window's tabs got their own ids points nowhere.
  const ownChoice = tabs.some((tab) => tab.id === localChoice?.tabId)
    ? localChoice
    : null
  const pointer = available
    ? isUnfollowedFunctionActivation(localChoice, serverActivation)
      ? serverActivation?.tabId
      : resolvePointer(ownChoice, serverActivation)
    : (localChoice?.tabId ?? local.activeTabId)
  // Following an agent's activation becomes this window's own choice, so a
  // later click elsewhere cannot bounce it back.
  useEffect(() => {
    if (!available) return
    if (!isUnfollowedFunctionActivation(localChoice, serverActivation)) return
    if (serverActivation) choose(serverActivation.tabId, serverActivation.at)
  }, [available, localChoice, serverActivation, choose])
  // No pointer (or one at a tab that is gone) lands on the
  // chat+traces tab, falling back to the first tab.
  const activeTab = resolveActiveTab(tabs, pointer)
  const activeTabId = activeTab.id

  // A write fired before the first server answer arrives (a keyboard
  // shortcut, a worker's panel-open) must not be lost when `tabs` flips from
  // the local copy to the server layout. Pre-hydration transforms are
  // composed and replayed through the server path once hydrated — composed,
  // because each is a delta rather than a full snapshot.
  const pendingWriteRef = useRef<WorkspaceTransform | null>(null)

  const persist = useCallback(
    (update: WorkspaceTransform) => {
      if (layoutSource === 'pending') {
        const previous = pendingWriteRef.current
        pendingWriteRef.current = previous
          ? (state) => update(previous(state))
          : update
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

  persistRef.current = persist

  useEffect(() => {
    const pending = pendingWriteRef.current
    if (!shouldFlushPendingWrite(layoutSource, pending !== null)) return
    pendingWriteRef.current = null
    if (pending !== null) persist(pending)
  }, [layoutSource, persist])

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
      // write that lands on a strip an agent just filled stays a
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
              [withPaneSplit(tab, beside.paneId, side, beside.screen ?? null)],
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

  const openScreen = useCallback(
    (screen: TabScreen, placement: ScreenPlacement = {}) => {
      const newScreenTabId = newTabId()
      const newPaneTabId = newPaneId()
      const stablePaneId = { current: null as string | null }
      // The tab this browser shows, which may not be the layout's shared pointer: a swap happens where the caller is.
      const requestTabId = activeTabId
      const update: WorkspaceTransform = (state) => {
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
          state.activeTabId,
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
      const preview = update({ tabs, activeTabId })
      if (preview.activeTabId !== activeTabId) choose(preview.activeTabId)
      persist(update)
    },
    [activeTabId, choose, persist, tabs],
  )

  const openScreenInTab = useCallback(
    (id: string, screen: TabScreen, placement: ScreenPlacement = {}) => {
      const newScreenTabId = newTabId()
      const newPaneTabId = newPaneId()
      const stablePaneId = { current: null as string | null }
      persist((state) => {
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
      })
    },
    [persist],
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

  return {
    layoutSource,
    tabs,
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
  }
}
