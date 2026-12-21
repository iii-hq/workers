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
): TraceListItem[] {
  const byId = new Map(rendered.map((t) => [t.traceId, t]))
  for (const t of answer) byId.set(t.traceId, t)
  return [...byId.values()]
    .sort((a, b) => b.startTime - a.startTime)
    .slice(0, limit)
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
    staleTime: 1000,
    // The collector already ladders timeouts internally; stacking the
    // default 3 retries on top would turn a failed seed into minutes.
    retry: 1,
  })

  // A scope/filter change is a DIFFERENT question — the previous answer's
  // rows must not linger under the new scope (measured live: the old
  // session's trace stayed on screen, under the new session's chip, for the
  // whole slow fetch). Dropping them also re-arms the loading skeleton.
  const scopeKey = JSON.stringify([
    filterParams,
    showSystem,
    debouncedSearch,
    attributeProjection,
    hiddenKey,
  ])
  // Pagination changes the page but not the result set. Keep the known total
  // while a new page loads; reset it only when filters/scope actually change.
  const resultSetKey = JSON.stringify([
    Object.entries(filterParams).filter(
      ([key]) => key !== 'offset' && key !== 'limit',
    ),
    showSystem,
    debouncedSearch,
    hiddenKey,
  ])
  const scopeKeyRef = useRef(scopeKey)
  const resultSetKeyRef = useRef(resultSetKey)
  useEffect(() => {
    if (scopeKeyRef.current === scopeKey) return
    const resultSetChanged = resultSetKeyRef.current !== resultSetKey
    scopeKeyRef.current = scopeKey
    resultSetKeyRef.current = resultSetKey
    setTraceListItems([])
    if (resultSetChanged) setTotalTraceCount(0)
    fingerprintRef.current = ''
    prevTraceIdsRef.current = new Set()
    acceptedRef.current = []
    pendingTracesRef.current = null
    setHeldTraces([])
    setNewTraceIds(new Set())
  }, [scopeKey, resultSetKey])

  useEffect(() => {
    if (!tracesData) return
    if (tracesData.memoryExporterDisabled) {
      setTraceListItems([])
      setTotalTraceCount(0)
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
    setTotalTraceCount(traceTotalForResponse(tracesData, traces.length))

    // A short answer is a degraded read, not traces leaving: keep the rows
    // it is missing until a complete answer arrives.
    if (isShortPage(tracesData) && acceptedRef.current.length > 0) {
      traces = fillShortPage(acceptedRef.current, traces, tracesData.limit)
    }
    acceptedRef.current = traces

    if (traces.length > 0) {
      traces.sort((a, b) => b.startTime - a.startTime)

      // The same rows can answer two different questions (for example the
      // unfiltered list followed by a text search that matches its only
      // row). Scope changes clear the rendered list, so a fingerprint from
      // the previous scope must never suppress the new scope's first answer.
      const fingerprint = `${scopeKey}\0${fingerprintTraceList(traces)}`
      if (fingerprint === fingerprintRef.current) return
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
      if (shouldDeferTraceUpdate(holdRef.current, hadPreviousRows)) {
        pendingTracesRef.current = traces
        setTraceListItems((rendered) => mergeHeldUpdates(rendered, traces))
        setHeldTraces(traces)
        return
      }

      setHeldTraces([])
      setTraceListItems(traces)
      setHasOtelConfigured(true)
    } else {
      // An empty answer from a working exporter is an empty list — the
      // no-observability message is reserved for the marker above.
      setHeldTraces([])
      setTraceListItems([])
      setHasOtelConfigured(true)
    }
  }, [tracesData, hiddenKey, scopeKey])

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
  useEffect(() => {
    isPausedRef.current = isPaused
  }, [isPaused])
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
        () => {
          if (!isPausedRef.current) refetchAll()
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
    setHasOtelConfigured(true)
  }, [])

  return {
    traceGroups,
    totalTraceCount,
    newTraceIds,
    setNewTraceIds,
    hasOtelConfigured,
    isQueryLoading,
    refetch,
    holdRef,
    heldTraces,
    flushPendingTraces,
  }
}
