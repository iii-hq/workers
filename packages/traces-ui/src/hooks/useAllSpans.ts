/**
 * Live feed of ALL spans across all traces for the masthead strip. The seed
 * first reads compact recent trace summaries, then fetches the spans only
 * for enough trace IDs to fill the seed budget. This avoids the expensive
 * global full-span scan while preserving parented internal spans from real
 * traces. The strip draws spans and never opens one, so the seed leaves out
 * their events and links: the invocation payloads, nearly all of the bytes.
 *
 * The seed runs on mount, on every activity tick (`lib/traces-activity`,
 * coalesced), and on reconnect, unpause and tab-visible; paused and hidden
 * tabs ignore ticks. Each seed MERGES into the map, keyed by `span_id`.
 * One seed only covers the newest few hundred spans — on a busy engine
 * that is a few seconds, and one burst of fat traces can be all of it — so
 * replacing the map on every seed emptied the strip of everything older
 * than the latest burst, and the bars flickered in and out with each read.
 *
 * Merging must not immortalize a pending span whose close was lost (an
 * engine restart), so pending spans are tracked by when a seed last
 * returned them: each seed re-reads the traces of the pending spans it
 * holds, and a pending span no seed has returned for `PENDING_UNSEEN_MS`
 * is dropped. Retention is bounded twice: settled spans older than the
 * strip's usable history are pruned, and a hard cap keeps a busy engine
 * from growing the map without limit (oldest effective-end evicted first).
 */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { StoredSpan, TraceSummary } from '../api/traces'
import { type TraceSource, useTraceSource } from '../host'
import { createRefetchCoalescer } from '../lib/refetchCoalescer'
import { isPendingSpan, toMs } from '../lib/traceTransform'

/** Forget spans that ended this long ago (strip window + wide slack). */
const RETENTION_MS = 120_000
/** Seed read size — bounds a busy engine's history, not the live feed. */
const SEED_LIMIT = 500
/**
 * Maximum compact summaries examined to find the seed's trace IDs. The
 * summary RPC prices by the spans it must load to aggregate, so this bounds
 * the engine's work per reseed: 500 summaries of ~40-span turns meant ~20k
 * spans decoded per tick — measured live under four concurrent turns at
 * ~8s per call, the single heaviest query on the connection (MOT-4621). The
 * strip only needs enough recent traces to fill `SEED_LIMIT` spans, which
 * 120 covers unless every recent trace is a single span.
 */
const SEED_TRACE_LIMIT = 120
/** Debounce over activity ticks before re-seeding the strip. */
const ACTIVITY_RESEED_DEBOUNCE_MS = 300
/** Floor between two consecutive activity-driven reseed STARTS: the seed is
 *  two engine reads (summaries + spans), so a busy engine gets at most one
 *  pair per second, one pair in flight (see `createRefetchCoalescer`). */
const ACTIVITY_RESEED_MIN_INTERVAL_MS = 1_000
/** Hard ceiling on retained spans; oldest effective-end evicted first. */
const MAX_SPANS = 2_500
/** A pending span no seed has returned for this long is dropped: its close
 *  was lost, or its trace can no longer be read. */
const PENDING_UNSEEN_MS = 15_000
/** Most traces of held pending spans re-read per seed. */
const PENDING_TRACE_LIMIT = 40
/** Let focus/visibility churn settle before the expensive seed read. */
const VISIBILITY_RESEED_DELAY_MS = 1_000

function effectiveEndMs(span: StoredSpan, now: number): number {
  return isPendingSpan(span) ? now : toMs(span.end_time_unix_nano)
}

/** A held span and the last time a seed returned it. */
export interface HeldSpan {
  span: StoredSpan
  seenAt: number
}

/**
 * Merge one seed into the held spans, keyed by `span_id`: a final span
 * never regresses to pending, settled spans past retention and pending
 * spans unseen for `PENDING_UNSEEN_MS` are dropped, and the map is capped
 * at `MAX_SPANS` (oldest effective end first). Returns a new map.
 */
export function mergeSeed(
  prev: ReadonlyMap<string, HeldSpan>,
  incoming: readonly StoredSpan[],
  now: number,
): Map<string, HeldSpan> {
  const next = new Map(prev)
  for (const span of incoming) {
    const current = next.get(span.span_id)
    if (current && !isPendingSpan(current.span) && isPendingSpan(span)) {
      continue
    }
    next.set(span.span_id, { span, seenAt: now })
  }
  for (const [id, held] of next) {
    const stale = isPendingSpan(held.span)
      ? now - held.seenAt > PENDING_UNSEEN_MS
      : now - effectiveEndMs(held.span, now) > RETENTION_MS
    if (stale) next.delete(id)
  }
  if (next.size > MAX_SPANS) {
    const byAge = [...next.entries()].sort(
      (a, b) => effectiveEndMs(a[1].span, now) - effectiveEndMs(b[1].span, now),
    )
    for (const [id] of byAge.slice(0, next.size - MAX_SPANS)) next.delete(id)
  }
  return next
}

/** Traces of the held pending spans, newest first, for the next seed. */
export function pendingTraceIdsOf(
  held: ReadonlyMap<string, HeldSpan>,
): string[] {
  const latest = new Map<string, number>()
  for (const { span } of held.values()) {
    if (!isPendingSpan(span)) continue
    const start = toMs(span.start_time_unix_nano)
    if ((latest.get(span.trace_id) ?? -1) < start) {
      latest.set(span.trace_id, start)
    }
  }
  return [...latest.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, PENDING_TRACE_LIMIT)
    .map(([id]) => id)
}

/**
 * The engine's live all-spans feed excludes exactly one internal class: the
 * engine's own machinery spans — internal (`iii.function.kind: internal` /
 * `engine::*`) AND parentless (context-free). Parented internal spans are
 * built-in calls made inside a real trace (a turn's `configuration::list`)
 * and DO stream. The seed must mirror that split, so it fetches with
 * `include_internal: true` and re-applies the machinery exclusion here —
 * otherwise builtin bars would flip in and out across a reseed.
 * Mirrors `is_context_free_internal_span` in
 * `iii/engine/src/workers/observability/mod.rs`.
 */
export function isContextFreeInternalSpan(span: StoredSpan): boolean {
  if (span.parent_span_id) return false
  return span.attributes.some(
    ([k, v]) =>
      (k === 'iii.function.kind' && v === 'internal') ||
      (k === 'function_id' &&
        typeof v === 'string' &&
        v.startsWith('engine::')),
  )
}

/** Select newest traces until their non-internal span counts fill the seed. */
export function selectSeedTraceIds(traces: readonly TraceSummary[]): string[] {
  const traceIds: string[] = []
  let spanCount = 0

  for (const trace of traces) {
    traceIds.push(trace.trace_id)
    spanCount += Math.max(1, trace.span_count)
    if (spanCount >= SEED_LIMIT) break
  }

  return traceIds
}

/**
 * Build a bounded recent-span seed without asking the engine to page every
 * stored span. The summary RPC is trace-first and compact; the detail RPC then
 * uses the archive's trace-id index and filters the same retention window the
 * client applies below.
 */
export async function fetchLiveSpanSeed(
  source: TraceSource,
  now = Date.now(),
  pendingTraceIds: readonly string[] = [],
): Promise<StoredSpan[]> {
  const summaries = await source.listTraces({
    include_internal: false,
    sort_by: 'start_time',
    sort_order: 'desc',
    limit: SEED_TRACE_LIMIT,
  })
  if (summaries.legacyContract) {
    const legacyResult = await source.traceSpans({
      search_all_spans: true,
      include_internal: true,
      include_events: false,
      sort_by: 'start_time',
      sort_order: 'desc',
      limit: SEED_LIMIT,
    })
    return legacyResult.spans
  }

  const traceIds = selectSeedTraceIds(summaries.traces)
  // Traces still running in the strip but past the newest-traces window:
  // re-read on their own so their closes land (and a lost close ages out).
  const covered = new Set(traceIds)
  const pending = pendingTraceIds.filter((id) => !covered.has(id))
  const read = (ids: string[], since?: number) =>
    source.traceSpans({
      trace_ids: ids,
      search_all_spans: true,
      include_internal: true,
      include_events: false,
      ...(since === undefined ? {} : { start_time: since }),
      sort_by: 'start_time',
      sort_order: 'desc',
      limit: SEED_LIMIT,
    })
  // The running read has no start floor: a span that started before the
  // retention window and is still open is exactly what it must find.
  const [recent, running] = await Promise.all([
    traceIds.length > 0 ? read(traceIds, now - RETENTION_MS) : null,
    pending.length > 0 ? read(pending) : null,
  ])
  return [...(recent?.spans ?? []), ...(running?.spans ?? [])]
}

export function useAllSpans(isPaused: boolean): readonly StoredSpan[] {
  const source = useTraceSource()
  const [spans, setSpans] = useState<ReadonlyMap<string, HeldSpan>>(new Map())
  const spansRef = useRef(spans)
  spansRef.current = spans
  const seedInFlightRef = useRef<Promise<void> | null>(null)

  const isPausedRef = useRef(isPaused)
  useEffect(() => {
    isPausedRef.current = isPaused
  }, [isPaused])

  // Seed read — run on mount, and re-run on reconnect and on unpause (ticks
  // were ignored while away). MERGES into the map; see the module
  // docstring.
  const seed = useCallback((): Promise<void> => {
    if (seedInFlightRef.current) return seedInFlightRef.current

    const request = (async () => {
      try {
        const seedSpans = await fetchLiveSpanSeed(
          source,
          Date.now(),
          pendingTraceIdsOf(spansRef.current),
        )
        const incoming = seedSpans.filter((s) => !isContextFreeInternalSpan(s))
        setSpans((prev) => mergeSeed(prev, incoming, Date.now()))
      } catch {
        // Traces unavailable (memory exporter off, transient error) — the
        // strip simply renders empty until data arrives.
      }
    })().finally(() => {
      if (seedInFlightRef.current === request) seedInFlightRef.current = null
    })
    seedInFlightRef.current = request
    return request
  }, [source])
  const seedRef = useRef(seed)
  useEffect(() => {
    seedRef.current = seed
    void seed()
  }, [seed])

  const wasPausedRef = useRef(isPaused)
  useEffect(() => {
    if (wasPausedRef.current && !isPaused) void seedRef.current()
    wasPausedRef.current = isPaused
  }, [isPaused])

  useEffect(() => {
    let stop: (() => void) | undefined
    let disposed = false

    const isHidden = () =>
      typeof document !== 'undefined' && document.visibilityState === 'hidden'

    {
      // Notify-then-query: each activity tick re-seeds the strip's recent
      // window (MERGE semantics, same reads as the initial seed). One seed
      // in flight at a time; a tick that lands mid-seed queues one trailing
      // reseed, so the strip always settles on the engine's latest state.
      const reseed = createRefetchCoalescer({
        run: () => seedRef.current(),
        debounceMs: ACTIVITY_RESEED_DEBOUNCE_MS,
        minIntervalMs: ACTIVITY_RESEED_MIN_INTERVAL_MS,
        shouldRun: () => !disposed && !isPausedRef.current && !isHidden(),
      })
      const offFeed = source.watch?.(
        () => {
          if (isPausedRef.current || isHidden()) return
          reseed.request()
        },
        () => {
          if (!isPausedRef.current) void seedRef.current()
        },
      )
      // Hidden-tab ticks are ignored above, so the map is stale after a
      // tab switch — re-seed on return, mirroring the list's recovery in
      // `useTraceData`. (MERGE semantics, see the module docstring.)
      let offVisibility: (() => void) | undefined
      if (typeof document !== 'undefined') {
        let visibilitySeedTimer: ReturnType<typeof setTimeout> | undefined
        const onVisible = () => {
          if (visibilitySeedTimer !== undefined) {
            clearTimeout(visibilitySeedTimer)
            visibilitySeedTimer = undefined
          }
          if (document.visibilityState === 'visible' && !isPausedRef.current) {
            visibilitySeedTimer = setTimeout(() => {
              visibilitySeedTimer = undefined
              if (!isPausedRef.current) void seedRef.current()
            }, VISIBILITY_RESEED_DELAY_MS)
          }
        }
        document.addEventListener('visibilitychange', onVisible)
        offVisibility = () => {
          document.removeEventListener('visibilitychange', onVisible)
          if (visibilitySeedTimer !== undefined) {
            clearTimeout(visibilitySeedTimer)
          }
        }
      }
      stop = () => {
        offFeed?.()
        offVisibility?.()
        reseed.dispose()
      }
    }

    return () => {
      disposed = true
      stop?.()
    }
  }, [source])

  return useMemo(() => [...spans.values()].map((h) => h.span), [spans])
}
