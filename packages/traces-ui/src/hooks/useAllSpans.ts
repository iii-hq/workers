/**
 * Live feed of ALL spans across all traces for the masthead strip. The seed
 * first lists the compact summaries of the traces that started inside its
 * time window (the strip's whole history on the first seed, the stretch
 * since the previous seed after that), then fetches those traces' spans in
 * bounded chunks. This avoids the expensive
 * global full-span scan while preserving parented internal spans from real
 * traces. The strip draws spans and never opens one, so the seed leaves out
 * their events and links: the invocation payloads, nearly all of the bytes.
 *
 * The seed runs on mount, on every activity tick (`lib/traces-activity`,
 * coalesced), and on reconnect, unpause and tab-visible; paused and hidden
 * tabs ignore ticks. Each seed MERGES into the map, keyed by `span_id`.
 * A seed only covers its window, so replacing the map on every seed would
 * empty the strip of everything older than the latest read — it did, when
 * the seed was "the newest few hundred spans": on a busy engine one burst
 * of fat traces was all of it, and bars flickered in and out with each read.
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
/** How far back the FIRST seed reads: the strip's 60s window plus slack, so
 *  the strip opens full instead of filling up from the right. */
const STRIP_HISTORY_MS = 75_000
/** Each later seed re-reads from this long before the previous seed
 *  started, so no stretch is skipped however long a seed takes, and
 *  children that close after their trace was first read still land. */
const SEED_OVERLAP_MS = 10_000
/**
 * Most trace summaries one seed lists. The seed lists by START TIME inside
 * its window rather than "the newest N": a fixed N covered a few seconds on
 * a busy engine (30 webhooks in one burst ate the whole budget), so the
 * strip held only its latest burst. A windowed list prices by the traces
 * in the window — after the first seed that is the few seconds since the
 * last one.
 */
const SEED_TRACE_LIMIT = 1_000
/** Spans one seed may bring in total, and per `engine::traces::spans`
 *  read: bounded reads keep each response well under the transport cap. */
const SEED_SPAN_BUDGET = 6_000
const SEED_SPAN_CHUNK = 1_500
/** Legacy engines (no summary contract) read one global page instead. */
const LEGACY_SEED_LIMIT = 500
/** Debounce over activity ticks before re-seeding the strip. */
const ACTIVITY_RESEED_DEBOUNCE_MS = 300
/** Floor between two consecutive activity-driven reseed STARTS: the seed is
 *  two engine reads (summaries + spans), so a busy engine gets at most one
 *  pair per second, one pair in flight (see `createRefetchCoalescer`). */
const ACTIVITY_RESEED_MIN_INTERVAL_MS = 1_000
/** Hard ceiling on retained spans; oldest effective-end evicted first. */
const MAX_SPANS = 6_000
/** A pending span no seed has returned for this long is dropped: its close
 *  was lost, or its trace can no longer be read. */
const PENDING_UNSEEN_MS = 15_000
/** Most traces re-read per seed with no start floor: those of held pending
 *  spans, and those activity ticks named that the window didn't cover. */
const REREAD_TRACE_LIMIT = 120
/** Most activity-named traces held between two seeds (most are inside the
 *  next window and need no extra read). */
const ACTIVE_TRACE_HOLD = 5_000
/** Traces per floor-less read, so one long trace can't crowd out the rest
 *  of the read's `SEED_SPAN_CHUNK`. */
const REREAD_CHUNK = 20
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
    .slice(0, REREAD_TRACE_LIMIT)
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

/** Where a seed's window starts: the strip's history on the first seed,
 *  then just before the previous seed. Exported for tests. */
export function seedWindowStart(
  now: number,
  lastSeedAt: number | null,
): number {
  const floor = now - STRIP_HISTORY_MS
  const start =
    lastSeedAt == null ? floor : Math.max(floor, lastSeedAt - SEED_OVERLAP_MS)
  // Whole milliseconds: the engine reads `start_time` as an integer and
  // rejects the whole call for a fraction (span starts convert from ns).
  return Math.floor(start)
}

/**
 * Split the window's traces (newest first) into span reads of at most
 * `SEED_SPAN_CHUNK` spans each, stopping at `SEED_SPAN_BUDGET`: a burst too
 * big for one seed keeps its newest traces. Exported for tests.
 */
export function chunkSeedTraceIds(traces: readonly TraceSummary[]): string[][] {
  const chunks: string[][] = []
  let chunk: string[] = []
  let chunkSpans = 0
  let total = 0
  for (const trace of traces) {
    const spans = Math.max(1, trace.span_count)
    if (total + spans > SEED_SPAN_BUDGET && total > 0) break
    if (chunkSpans + spans > SEED_SPAN_CHUNK && chunk.length > 0) {
      chunks.push(chunk)
      chunk = []
      chunkSpans = 0
    }
    chunk.push(trace.trace_id)
    chunkSpans += spans
    total += spans
  }
  if (chunk.length > 0) chunks.push(chunk)
  return chunks
}

/** The traces a seed re-reads with no start floor: held pending spans'
 *  traces first, then the ones activity ticks named, deduped and capped.
 *  Exported for tests. */
export function rereadTraceIds(
  pending: readonly string[],
  active: Iterable<string>,
): string[] {
  const out = new Set(pending)
  for (const id of active) {
    if (out.size >= REREAD_TRACE_LIMIT) break
    out.add(id)
  }
  return [...out].slice(0, REREAD_TRACE_LIMIT)
}

/** Newest span start in a seed (ms), the next seed's window anchor: the
 *  engine's clock, not the browser's, so a skewed clock can't skip a
 *  stretch. `null` when the seed brought nothing. Exported for tests. */
export function newestSpanStart(spans: readonly StoredSpan[]): number | null {
  let newest: number | null = null
  for (const span of spans) {
    const start = toMs(span.start_time_unix_nano)
    if (newest == null || start > newest) newest = start
  }
  return newest == null ? null : Math.floor(newest)
}

/**
 * One seed: list the traces that started inside the window, then read
 * their spans in bounded chunks, plus — with no start floor — the traces
 * of spans the strip still holds as running (so their closes land, and a
 * lost close ages out) and the traces activity ticks named that started
 * before the window (a long trace's later children).
 */
export async function fetchLiveSpanSeed(
  source: TraceSource,
  now = Date.now(),
  pendingTraceIds: readonly string[] = [],
  since: number = seedWindowStart(now, null),
  activeTraceIds: Iterable<string> = [],
): Promise<StoredSpan[]> {
  const summaries = await source.listTraces({
    include_internal: false,
    start_time: since,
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
      limit: LEGACY_SEED_LIMIT,
    })
    return legacyResult.spans
  }

  const chunks = chunkSeedTraceIds(summaries.traces)
  const covered = new Set(chunks.flat())
  const uncovered = (ids: Iterable<string>) =>
    [...ids].filter((id) => !covered.has(id))
  const pending = rereadTraceIds(
    uncovered(pendingTraceIds),
    uncovered(activeTraceIds),
  )
  const read = (ids: string[], floor?: number) =>
    source.traceSpans({
      trace_ids: ids,
      search_all_spans: true,
      include_internal: true,
      include_events: false,
      ...(floor === undefined ? {} : { start_time: floor }),
      sort_by: 'start_time',
      sort_order: 'desc',
      limit: SEED_SPAN_CHUNK,
    })
  const rereads: string[][] = []
  for (let i = 0; i < pending.length; i += REREAD_CHUNK) {
    rereads.push(pending.slice(i, i + REREAD_CHUNK))
  }
  const results = await Promise.all([
    ...chunks.map((ids) => read(ids, since)),
    ...rereads.map((ids) => read(ids)),
  ])
  return results.flatMap((r) => r.spans)
}

export interface AllSpansFeed {
  spans: readonly StoredSpan[]
  /** The first seed has answered (with spans or without). */
  seeded: boolean
  /** When the last activity tick landed (`Date.now()`), 0 before any: the
   *  engine is busy even while its reads lag behind. */
  lastActivityRef: { readonly current: number }
}

export function useAllSpans(isPaused: boolean): AllSpansFeed {
  const source = useTraceSource()
  const [spans, setSpans] = useState<ReadonlyMap<string, HeldSpan>>(new Map())
  const [seeded, setSeeded] = useState(false)
  const lastActivityRef = useRef(0)
  const spansRef = useRef(spans)
  spansRef.current = spans
  /** When the last successful seed started: the next one reads from just
   *  before it (`seedWindowStart`). */
  const lastSeedAtRef = useRef<number | null>(null)
  const seedInFlightRef = useRef<Promise<void> | null>(null)
  /** Traces activity ticks named since the last seed started. */
  const activeTraceIdsRef = useRef(new Set<string>())

  const isPausedRef = useRef(isPaused)
  useEffect(() => {
    isPausedRef.current = isPaused
  }, [isPaused])

  // Seed read — run on mount, and re-run on reconnect and on unpause (ticks
  // were ignored while away). MERGES into the map; see the module
  // docstring.
  // `fresh`: don't join the seed in flight (a reconnect: it was sent on the
  // dropped socket and only settles at its timeout).
  const seed = useCallback(
    (fresh = false): Promise<void> => {
      if (seedInFlightRef.current && !fresh) return seedInFlightRef.current

      const active = activeTraceIdsRef.current
      activeTraceIdsRef.current = new Set()
      const request = (async () => {
        try {
          const startedAt = Date.now()
          const seedSpans = await fetchLiveSpanSeed(
            source,
            startedAt,
            pendingTraceIdsOf(spansRef.current),
            seedWindowStart(startedAt, lastSeedAtRef.current),
            active,
          )
          lastSeedAtRef.current = Math.max(
            newestSpanStart(seedSpans) ?? Number.NEGATIVE_INFINITY,
            lastSeedAtRef.current ?? startedAt,
          )
          const incoming = seedSpans.filter(
            (s) => !isContextFreeInternalSpan(s),
          )
          setSpans((prev) => mergeSeed(prev, incoming, Date.now()))
          setSeeded(true)
        } catch {
          // Traces unavailable (memory exporter off, transient error) — the
          // strip simply renders empty until data arrives. The ticks' traces
          // go back for the next seed.
          for (const id of active) activeTraceIdsRef.current.add(id)
          setSeeded(true)
        }
      })().finally(() => {
        if (seedInFlightRef.current === request) seedInFlightRef.current = null
      })
      seedInFlightRef.current = request
      return request
    },
    [source],
  )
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
        (traceIds) => {
          lastActivityRef.current = Date.now()
          if (isPausedRef.current || isHidden()) return
          const active = activeTraceIdsRef.current
          for (const id of traceIds) {
            if (active.size >= ACTIVE_TRACE_HOLD) break
            active.add(id)
          }
          reseed.request()
        },
        // Reconnected: start a fresh seed instead of waiting on the one
        // sent on the dropped socket.
        () => {
          if (isPausedRef.current) return
          seedInFlightRef.current = null
          reseed.restart()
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

  const list = useMemo(() => [...spans.values()].map((h) => h.span), [spans])
  return useMemo(
    () => ({ spans: list, seeded, lastActivityRef }),
    [list, seeded],
  )
}
