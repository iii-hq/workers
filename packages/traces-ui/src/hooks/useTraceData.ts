import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect, useRef, useState } from 'react'
import type { TracesFilterParams, TracesResponse } from '../api/traces'
import { useTraceSource } from '../host'
import { createRefetchCoalescer } from '../lib/refetchCoalescer'
import { withHiddenFunctionExclusions } from '../lib/traceFilters'
import {
  fingerprintTraceList,
  mapTraceSummaryToListItem,
} from '../lib/traceListItem'

const DEFAULT_TRACE_PAGE_SIZE = 50
const EMPTY_ROWS: TraceListItem[] = []

/** Client-side debounce over activity ticks before refetching. The engine
 *  already coalesces to ~one tick per 300ms window and the coalescer below
 *  keeps one refetch in flight, so this only needs to fold ticks that land
 *  within the same frame or two — every millisecond here is on the path
 *  between a turn starting and its row showing. */
const ACTIVITY_REFETCH_DEBOUNCE_MS = 100
/** Floor between two consecutive activity-driven refetch STARTS of the list
 *  and of the group aggregate — every list shape, the session-scoped and
 *  text-searched ones included. Under sustained activity the engine sees one
 *  scan per surface per second at most, and the rows update at a steady
 *  cadence instead of in bursts (see `createRefetchCoalescer`).
 *
 *  The scoped/searched seeds used to ride a 10s cooldown instead: that
 *  protected a full-span sweep (parallel multi-MB windows) that no longer
 *  exists — `engine::traces::list` answers those shapes with compact
 *  summaries in ~0.5s (measured), and the coalescer already keeps one scan
 *  in flight. With a chat open, the list is ALWAYS session-scoped, so the
 *  cooldown was the whole reason a turn's trace took up to ten seconds to
 *  show while the engine had it within 100ms of the send (MOT-4621). */
export const ACTIVITY_REFETCH_MIN_INTERVAL_MS = 1_000

/**
 * How many traces arrived while the list was held. The held answer is one
 * page, so counting its rows that are not on screen stops at the page size
 * ("50 new" while 340 waited, measured live). When every held row is new
 * the page can't tell how many more there are; the growth of the total
 * since the rows on screen landed can, as long as nothing was evicted in
 * between. `more` says the count is a floor, for the "50+ new" spelling.
 * Exported for tests.
 */
export function heldArrivalCount({
  newVisible,
  newOnPage,
  heldPageSize,
  totalNow,
  totalLanded,
}: {
  /** held rows not on screen that will show once landed */
  newVisible: number
  /** held rows not on screen, span-filtered ones included */
  newOnPage: number
  /** rows in the held answer */
  heldPageSize: number
  /** the total as of the held answer */
  totalNow: number
  /** the total when the rows on screen landed */
  totalLanded: number | null
}): { count: number; more: boolean } {
  if (newVisible === 0) return { count: 0, more: false }
  // Some held rows were already on screen: every new one fits the page,
  // so the page count is exact.
  if (newOnPage < heldPageSize) return { count: newVisible, more: false }
  const grown = totalLanded === null ? 0 : totalNow - totalLanded
  // The total's growth counts span-filtered arrivals too, so it is only
  // the answer while the filter hides none of the page.
  if (newVisible === newOnPage && grown > newOnPage) {
    return { count: grown, more: false }
  }
  return { count: newVisible, more: true }
}

/**
 * Whether the rows on screen answer the previous question (`rowsScopeKey`
 * is the scope they landed for), and whether the new question failed — a
 * failed read leaves nothing to dim the old rows FOR, so they go rather
 * than keep presenting the previous answer. Exported for tests.
 */
export function previousAnswerState(
  rowsScopeKey: string | null,
  scopeKey: string,
  isError: boolean,
): { showingPrevious: boolean; previousFailed: boolean } {
  const previous = rowsScopeKey !== null && rowsScopeKey !== scopeKey
  return {
    showingPrevious: previous && !isError,
    previousFailed: previous && isError,
  }
}

export function shouldDeferTraceUpdate(
  held: boolean,
  hadPreviousRows: boolean,
): boolean {
  return held && hadPreviousRows
}

/**
 * While the list is HELD (the user is reading it: pointer over the rows,
 * scrolled away from the top, on a later page, or a detail expanded), a
 * fresh answer must not move anything — no rows entering or leaving, no
 * reordering. Rows already on screen still take their in-place updates
 * (status, duration, late tags), because those never shift layout. Returns
 * `rendered` itself when nothing on screen changed, so memos hold.
 */
export function mergeHeldUpdates(
  rendered: TraceListItem[],
  latest: readonly TraceListItem[],
): TraceListItem[] {
  const byId = new Map(latest.map((t) => [t.traceId, t]))
  let changed = false
  const next = rendered.map((row) => {
    const update = byId.get(row.traceId)
    if (!update || update === row) return row
    changed = true
    return update
  })
  return changed ? next : rendered
}

/**
 * Whether an answer came back SHORT: fewer rows than its own `total` says
 * this page holds. The engine counts the page and reads its rows in two
 * separate reads; under load (archive eviction, a vacuum, a busy SQLite
 * connection) the second read can fail and quietly answer with only the
 * traces still in memory — measured live as an empty page over a 27k
 * total, then 1, 2, 9 rows while the archive recovered. Legacy answers are
 * counted from their own rows, so they are never short. Exported for tests.
 */
export function isShortPage(response: TracesResponse): boolean {
  if (response.legacyContract) return false
  const expected = Math.min(
    response.limit,
    Math.max(0, response.total - response.offset),
  )
  return (response.traces?.length ?? 0) < expected
}

/**
 * Fill a short answer with the rows already on screen: the answer's rows
 * win, rows it is missing stay, newest first, cut to the page size. A full
 * answer replaces the page as usual, so rows that are really gone leave on
 * the next complete read instead of flashing out and back. Exported for
 * tests.
 */
export function fillShortPage(
  rendered: readonly TraceListItem[],
  answer: readonly TraceListItem[],
  limit: number,
  compare: TraceRowComparator = traceRowComparator('start_time', 'desc'),
): TraceListItem[] {
  const byId = new Map(rendered.map((t) => [t.traceId, t]))
  for (const t of answer) byId.set(t.traceId, t)
  return [...byId.values()].sort(compare).slice(0, limit)
}

export type TraceRowComparator = (a: TraceListItem, b: TraceListItem) => number

/**
 * The list's row order for a sort, as the engine orders it: by the sort
 * key, ties broken by trace id, the whole order reversed for `desc`. The
 * engine already answers in this order; the page re-sorts only rows it
 * merges itself (a short page's fill, a legacy answer). It used to sort
 * every answer newest-first, whatever sort was picked — Duration and
 * Asc pages came out in start-time order. Exported for tests.
 */
export function traceRowComparator(
  sortBy: TracesFilterParams['sort_by'] = 'start_time',
  sortOrder: TracesFilterParams['sort_order'] = 'desc',
  now: number = Date.now(),
): TraceRowComparator {
  const key = (row: TraceListItem): number | string => {
    if (sortBy === 'duration') {
      // A running trace counts as running until now, like the engine.
      return row.duration ?? (row.endTime ?? now) - row.startTime
    }
    if (sortBy === 'service_name') return row.workers[0] ?? ''
    return row.startTime
  }
  const direction = sortOrder === 'asc' ? 1 : -1
  return (a, b) => {
    const ka = key(a)
    const kb = key(b)
    const cmp =
      ka < kb
        ? -1
        : ka > kb
          ? 1
          : a.traceId < b.traceId
            ? -1
            : a.traceId > b.traceId
              ? 1
              : 0
    return cmp * direction
  }
}

export interface TraceListItem {
  traceId: string
  rootOperation: string
  functionId?: string
  topic?: string
  status: 'ok' | 'error' | 'pending'
  startTime: number
  endTime?: number
  duration?: number
  spanCount: number
  workers: string[]
  /** Root/row span attributes, normalized to a flat object. */
  attributes?: Record<string, unknown>
  /** Trace-level tags merged by `engine::traces::list`. */
  traceTags?: Record<string, string>
}

export interface UseTraceDataOptions {
  filterParams: TracesFilterParams
  showSystem: boolean
  debouncedSearch: string
  isPaused: boolean
  /**
   * Root functions to drop from the list (exact `function_id` /
   * `faas.invoked_name` match on the row). Sent to the engine so `total`
   * and server pages describe the same result set; retained client-side as
   * a defensive check for older engines.
   */
  hiddenFunctions?: string[]
  /** Arbitrary attributes required by the active row-label view. */
  attributeProjection?: string[]
}

export interface UseTraceDataReturn {
  traceGroups: TraceListItem[]
  /** Total matching traces before server pagination. */
  totalTraceCount: number
  newTraceIds: Set<string>
  setNewTraceIds: React.Dispatch<React.SetStateAction<Set<string>>>
  /** `false` ONLY on the engine's definitive "memory exporter not enabled"
   *  answer; `null` while no response has settled yet (render loading, not
   *  the no-observability message); `true` once any response proves the
   *  pipeline — an empty result is an empty list, not missing observability. */
  hasOtelConfigured: boolean | null
  isQueryLoading: boolean
  /**
   * The rows (and the total) on screen answer the PREVIOUS question while
   * the new one — another page, sort, search or filter — is in flight.
   * They stay up instead of blanking to a skeleton for the length of a slow
   * engine scan; the page dims them and makes them inert, so they never
   * pass for the new answer.
   */
  isShowingPrevious: boolean
  /** The total when the rows on screen landed (null before any): what the
   *  held "N new" count measures growth against. */
  landedTotal: number | null
  refetch: () => void
  /** While `true`, structural changes to the list (rows entering or
   *  leaving, order) are held back; rows on screen still update in place.
   *  The page sets it from what the user is doing (see index.tsx). */
  holdRef: React.RefObject<boolean>
  /** The latest answer while it is held back (empty otherwise): the page
   *  derives the "new traces" pill from it against the rows on screen. */
  heldTraces: readonly TraceListItem[]
  /** Apply the held answer now: rows enter, leave and reorder. */
  flushPendingTraces: () => void
}

export function hiddenFunctionsKey(hiddenFunctions?: string[]): string {
  return JSON.stringify(hiddenFunctions ?? [])
}

export function filterHiddenTraceRows(
  traces: TraceListItem[],
  serializedHiddenFunctions: string,
): TraceListItem[] {
  const hidden = JSON.parse(serializedHiddenFunctions) as string[]
  if (hidden.length === 0) return traces
  return traces.filter(
    (trace) => !(trace.functionId && hidden.includes(trace.functionId)),
  )
}

/**
 * Rows still playing their arrival flash keep it when the next answer lands:
 * replacing the set would cut the animation short on every refetch during a
 * busy stretch. Ids no longer on the page are dropped so the set stays
 * bounded even where `animationend` never fires (reduced motion).
 */
export function mergeNewTraceIds(
  previous: ReadonlySet<string>,
  fresh: ReadonlySet<string>,
  listed: ReadonlySet<string>,
): Set<string> {
  const next = new Set<string>()
  for (const id of previous) if (listed.has(id)) next.add(id)
  for (const id of fresh) next.add(id)
  return next
}

export function traceTotalForResponse(
  response: TracesResponse,
  filteredTraceCount: number,
): number {
  return response.legacyContract ? filteredTraceCount : response.total
}

export function buildTraceListRequestParams({
  filterParams,
  showSystem,
  debouncedSearch,
  hiddenFunctions,
  attributeProjection,
}: Omit<UseTraceDataOptions, 'isPaused'>): TracesFilterParams {
  const engineFilters = withHiddenFunctionExclusions(
    filterParams,
    hiddenFunctions,
  )
  const params = {
    ...engineFilters,
    ...(debouncedSearch && !engineFilters.name
      ? { name: debouncedSearch, search_all_spans: true }
      : {}),
    include_internal: showSystem,
    attribute_projection: attributeProjection,
  }
  return {
    ...params,
    offset: params.offset ?? 0,
    limit: params.limit ?? DEFAULT_TRACE_PAGE_SIZE,
  }
}

export function useTraceData({
  filterParams,
  showSystem,
  debouncedSearch,
  isPaused,
  hiddenFunctions,
  attributeProjection,
}: UseTraceDataOptions): UseTraceDataReturn {
  const source = useTraceSource()
  const [traceGroups, setTraceListItems] = useState<TraceListItem[]>([])
  const [totalTraceCount, setTotalTraceCount] = useState(0)
  const [hasOtelConfigured, setHasOtelConfigured] = useState<boolean | null>(
    null,
  )
  const [newTraceIds, setNewTraceIds] = useState<Set<string>>(new Set())

  const fingerprintRef = useRef<string>('')
  const prevTraceIdsRef = useRef<Set<string>>(new Set())
  /** The last rows this scope accepted — what a short answer is filled from. */
  const acceptedRef = useRef<TraceListItem[]>([])

  const holdRef = useRef(false)
  const pendingTracesRef = useRef<TraceListItem[] | null>(null)
  const [heldTraces, setHeldTraces] = useState<readonly TraceListItem[]>([])
  const hiddenKey = hiddenFunctionsKey(hiddenFunctions)

  const {
    data: tracesData,
    isLoading: isQueryLoading,
    isError,
    isStale: isQueryStale,
    fetchStatus,
    refetch,
  } = useQuery({
    queryKey: [
      'traces',
      filterParams,
      showSystem,
      debouncedSearch,
      attributeProjection,
      hiddenKey,
    ],
    queryFn: async (): Promise<TracesResponse> => {
      // The engine returns one compact summary per trace even when child
      // spans are searched. Preserve the caller's offset/limit so the list
      // pages in the engine instead of retaining an arbitrary 500-row window.
      return source.listTraces(
        buildTraceListRequestParams({
          filterParams,
          showSystem,
          debouncedSearch,
          hiddenFunctions,
          attributeProjection,
        }),
      )
    },
    // This query is the SEED read, re-run on demand: the span source's
    // coalesced `{trace_ids}` tick invalidates it (notify-then-query, see
    // the effect below) — no polling interval. Reconnect / tab-visible
    // re-seed once to recover anything missed while away.
    refetchInterval: false,
    // Paused, an answer already read IS the snapshot: paging back to a page
    // read before the pause must show it, not re-read the live store (QA:
    // page 1 came back with newer rows and a bigger total under "Paused").
    // Pages never read before ride the pinned snapshot instead (see
    // `withSnapshotPin`).
    staleTime: isPaused ? Number.POSITIVE_INFINITY : 1000,
    // The collector already ladders timeouts internally; stacking the
    // default 3 retries on top would turn a failed seed into minutes.
    retry: 1,
  })

  // A scope/filter/page change is a DIFFERENT question. Its first answer
  // can take seconds (a full engine scan: 5-16s measured at 25k traces),
  // and blanking the list to a skeleton for that long — header at
  // "0 Traces", pager gone, nothing to page back with — read as broken. So
  // the previous rows and total STAY, and `rowsScopeKey` records which
  // question they answer: while it differs from `scopeKey` they are the
  // previous answer, which the page dims and makes inert. They must never
  // pass for the new scope's rows (measured live: the old session's trace
  // stayed on screen, under the new session's chip, for the whole slow
  // fetch) — hence dimmed, never silently kept. Everything that ties rows
  // to the old scope (held answer, arrival flashes, short-page fill) still
  // resets here.
  const scopeKey = JSON.stringify([
    filterParams,
    showSystem,
    debouncedSearch,
    attributeProjection,
    hiddenKey,
  ])
  const [rowsScopeKey, setRowsScopeKeyState] = useState<string | null>(null)
  const rowsScopeKeyRef = useRef<string | null>(null)
  const setRowsScopeKey = useCallback((key: string) => {
    rowsScopeKeyRef.current = key
    setRowsScopeKeyState(key)
  }, [])
  const [landedTotal, setLandedTotal] = useState<number | null>(null)
  const totalRef = useRef(0)
  const scopeKeyRef = useRef(scopeKey)
  useEffect(() => {
    if (scopeKeyRef.current === scopeKey) return
    scopeKeyRef.current = scopeKey
    fingerprintRef.current = ''
    prevTraceIdsRef.current = new Set()
    acceptedRef.current = []
    pendingTracesRef.current = null
    setHeldTraces([])
    setNewTraceIds(new Set())
  }, [scopeKey])

  // A new scope can answer at once from the cache (back to the previous
  // page, a sort toggled back) with an answer read long ago, while the
  // fresh read is still in flight. Landing it as THE answer made the total
  // step backwards for a moment (QA: 7,114 → 7,094 → 7,162). Such an answer
  // lands as the PREVIOUS answer instead — rows shown, dimmed, the total
  // left alone — until the fresh read arrives.
  const answerIsFresh = !(isQueryStale && fetchStatus !== 'idle')

  useEffect(() => {
    if (!tracesData) return
    const fresh = answerIsFresh || rowsScopeKeyRef.current === scopeKey
    if (tracesData.memoryExporterDisabled) {
      setTraceListItems([])
      setTotalTraceCount(0)
      setRowsScopeKey(scopeKey)
      setHasOtelConfigured(false)
      return
    }
    let traces: TraceListItem[] = (tracesData.traces ?? []).map(
      mapTraceSummaryToListItem,
    )

    // Defensive compatibility for engines that ignore exclude_attributes.
    // JSON preserves commas and other valid characters inside function IDs.
    traces = filterHiddenTraceRows(traces, hiddenKey)

    // New Engines already exclude hidden rows before pagination and own the
    // global total. A legacy response was aggregated and filtered locally, so
    // its only honest total is the number of compatible rows on this page.
    const total = traceTotalForResponse(tracesData, traces.length)
    if (fresh) {
      totalRef.current = total
      setTotalTraceCount(total)
    }

    // The engine answers in the chosen sort's order; only rows the page
    // merges itself are re-sorted, with the same order.
    const compare = traceRowComparator(
      filterParams.sort_by,
      filterParams.sort_order,
    )
    if (tracesData.legacyContract) traces.sort(compare)

    // A short answer is a degraded read, not traces leaving: keep the rows
    // it is missing until a complete answer arrives.
    if (isShortPage(tracesData) && acceptedRef.current.length > 0) {
      traces = fillShortPage(
        acceptedRef.current,
        traces,
        tracesData.limit,
        compare,
      )
    }
    acceptedRef.current = traces

    if (traces.length > 0) {
      // The same rows can answer two different questions (for example the
      // unfiltered list followed by a text search that matches its only
      // row). Scope changes clear the rendered list, so a fingerprint from
      // the previous scope must never suppress the new scope's first answer.
      const fingerprint = `${scopeKey}\0${fingerprintTraceList(traces)}`
      if (fingerprint === fingerprintRef.current) {
        // The fresh read confirmed the cached answer already on screen.
        if (fresh && rowsScopeKeyRef.current !== scopeKey) {
          setRowsScopeKey(scopeKey)
          setLandedTotal(total)
        }
        return
      }
      fingerprintRef.current = fingerprint

      const currentIds = new Set(traces.map((t) => t.traceId))
      const hadPreviousRows = prevTraceIdsRef.current.size > 0
      if (hadPreviousRows) {
        const freshIds = new Set<string>()
        for (const id of currentIds) {
          if (!prevTraceIdsRef.current.has(id)) freshIds.add(id)
        }
        if (freshIds.size > 0) {
          setNewTraceIds((prev) => mergeNewTraceIds(prev, freshIds, currentIds))
        }
      }
      prevTraceIdsRef.current = currentIds

      // Freeze churn only when there is already a rendered list whose row
      // positions must stay stable while the user reads it. A scope/search
      // change clears the list first; deferring that scope's first answer
      // while the user is still hovering the search field would leave an
      // empty screen until the pointer happened to leave the traces pane.
      // Held answers still refresh the rows on screen in place, and the
      // pill counts what is waiting above the fold.
      // Rows still waiting on their scope's fresh answer are never held:
      // holding would keep the cached answer dimmed for as long as the
      // pointer stays on the list.
      if (
        rowsScopeKeyRef.current === scopeKey &&
        shouldDeferTraceUpdate(holdRef.current, hadPreviousRows)
      ) {
        pendingTracesRef.current = traces
        setTraceListItems((rendered) => mergeHeldUpdates(rendered, traces))
        setHeldTraces(traces)
        return
      }

      setHeldTraces([])
      setTraceListItems(traces)
      if (fresh) {
        setRowsScopeKey(scopeKey)
        setLandedTotal(total)
      }
      setHasOtelConfigured(true)
    } else {
      // An empty answer from a working exporter is an empty list — the
      // no-observability message is reserved for the marker above. A
      // cached empty answer waits for the fresh read: the previous rows
      // stay up, dimmed, rather than flash an empty state.
      if (!fresh) return
      setHeldTraces([])
      setTraceListItems([])
      setRowsScopeKey(scopeKey)
      setLandedTotal(total)
      setHasOtelConfigured(true)
    }
  }, [
    tracesData,
    hiddenKey,
    scopeKey,
    answerIsFresh,
    filterParams.sort_by,
    filterParams.sort_order,
    setRowsScopeKey,
  ])

  // ── Event-driven refetch (notify-then-query) ────────────────────────────
  // The engine coalesces span activity into one `{ trace_ids }` call of
  // `observability::on-span` per ~300ms window; each tick re-runs the seeded,
  // FILTERED queries — the engine stays the single owner of filter and tag
  // semantics, an idle engine produces zero traffic, and there is no
  // client-side append/merge to drift from the server's view. Pause /
  // tab-hidden freeze it; reconnect and tab-visible re-seed once to recover
  // anything missed while away. Subscribes once for the hook's lifetime.
  //
  // Ticks never CANCEL a refetch in flight: each surface runs one scan at a
  // time, a tick that lands mid-scan queues exactly one trailing rerun, and
  // consecutive scans keep a 1s floor. Invalidating on every tick used to
  // cancel the in-flight fetch client-side while the engine kept executing
  // it — under a busy session the overlapping scans pushed latency past the
  // tick interval and the list froze until the activity paused, then jumped
  // (MOT-4621). See `createRefetchCoalescer`.
  const qc = useQueryClient()
  const isPausedRef = useRef(isPaused)
  // Resuming re-reads once: every tick that landed while paused was
  // dropped, and on a quiet engine the next tick may be a long way off.
  const wasPausedRef = useRef(isPaused)
  useEffect(() => {
    isPausedRef.current = isPaused
    if (wasPausedRef.current && !isPaused) {
      for (const queryKey of [
        ['traces'],
        ['traceGroups'],
        ['traceGroupMembers'],
      ]) {
        void qc.invalidateQueries({ queryKey }, { cancelRefetch: false })
      }
    }
    wasPausedRef.current = isPaused
  }, [isPaused, qc])
  useEffect(() => {
    let stop: (() => void) | undefined
    let disposed = false

    const isHidden = () =>
      typeof document !== 'undefined' && document.visibilityState === 'hidden'
    const canRefetch = () => !disposed && !isPausedRef.current && !isHidden()

    // `cancelRefetch: false` keeps react-query from abandoning a fetch that is
    // already running; the coalescer guarantees there is at most one anyway.
    const invalidate = (queryKey: readonly unknown[]) =>
      qc.invalidateQueries({ queryKey }, { cancelRefetch: false })

    const traces = createRefetchCoalescer({
      run: () => invalidate(['traces']),
      debounceMs: ACTIVITY_REFETCH_DEBOUNCE_MS,
      minIntervalMs: ACTIVITY_REFETCH_MIN_INTERVAL_MS,
      shouldRun: canRefetch,
    })
    const groups = createRefetchCoalescer({
      run: () =>
        Promise.all([
          invalidate(['traceGroups']),
          invalidate(['traceGroupMembers']),
        ]),
      debounceMs: ACTIVITY_REFETCH_DEBOUNCE_MS,
      minIntervalMs: ACTIVITY_REFETCH_MIN_INTERVAL_MS,
      shouldRun: canRefetch,
    })
    const refetchAll = () => {
      traces.request()
      groups.request()
    }

    {
      const offActivity = source.watch?.(
        () => {
          if (isPausedRef.current || isHidden()) return
          refetchAll()
        },
        // Reconnected: reads sent on the dropped socket only settle at their
        // timeout, and the coalescers would wait for them. Cancel them and
        // read again at once.
        () => {
          if (isPausedRef.current) return
          void Promise.all(
            ['traces', 'traceGroups', 'traceGroupMembers'].map((key) =>
              qc.cancelQueries({ queryKey: [key] }),
            ),
          ).then(() => {
            if (disposed) return
            traces.restart()
            groups.restart()
          })
        },
      )

      let offVisibility: (() => void) | undefined
      if (typeof document !== 'undefined') {
        const onVisible = () => {
          if (document.visibilityState === 'visible' && !isPausedRef.current) {
            refetchAll()
          }
        }
        document.addEventListener('visibilitychange', onVisible)
        offVisibility = () =>
          document.removeEventListener('visibilitychange', onVisible)
      }

      stop = () => {
        offActivity?.()
        offVisibility?.()
      }
    }

    return () => {
      disposed = true
      stop?.()
      traces.dispose()
      groups.dispose()
    }
  }, [qc, source])

  const flushPendingTraces = useCallback(() => {
    const pending = pendingTracesRef.current
    if (!pending) return
    pendingTracesRef.current = null
    setHeldTraces([])
    setTraceListItems(pending)
    setLandedTotal(totalRef.current)
    setHasOtelConfigured(true)
  }, [])

  const { showingPrevious, previousFailed } = previousAnswerState(
    rowsScopeKey,
    scopeKey,
    isError,
  )

  return {
    traceGroups: previousFailed ? EMPTY_ROWS : traceGroups,
    totalTraceCount: previousFailed ? 0 : totalTraceCount,
    newTraceIds,
    setNewTraceIds,
    hasOtelConfigured,
    isQueryLoading,
    isShowingPrevious: showingPrevious,
    landedTotal,
    refetch,
    holdRef,
    heldTraces,
    flushPendingTraces,
  }
}
