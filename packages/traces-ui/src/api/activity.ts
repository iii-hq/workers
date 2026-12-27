/**
 * Trace activity feed for the devtools Traces view — the notify-then-query
 * model that replaces the removed span streams (`iii:devtools:trace-rows` /
 * `trace-spans` / `all-spans`).
 *
 * The engine's observability worker coalesces span activity into one
 * `{ trace_ids }` event per ~300ms window and calls
 * `observability::on-span` with it — on span START (live pending
 * snapshots) as well as on close, for every non-internal span. The payload
 * carries ids only, never span data: each surface keeps doing its own seeded
 * read and re-runs that query when an event lands, so the engine remains the
 * single owner of filter semantics (list filters, tag merging, tree
 * correction) and an idle engine produces zero traffic. A dropped event is
 * not fatal — the next event or the caller's reconnect/visibility re-seed
 * self-heals.
 *
 * The handler is named with the `iii::` prefix (`is_iii_builtin_function_id`)
 * and the engine's span source additionally excludes observer-delivery and
 * internal spans (by attribute or span name) before they can re-arm the
 * window, so reacting to an event by querying can never feed the next one.
 */

import type { EngineClient } from './engine'

/** iii:: prefix → engine-internal → delivery spans hidden from the feed. */
const TRACE_ACTIVITY_FN = 'iii::console::trace_activity'
/** The engine's span-activity source, hosted in `default`. */
const ON_SPAN_FN = 'observability::on-span'

/**
 * Pull the `trace_ids` out of an `observability::on-span` event. The
 * observer receives `{ trace_ids: string[] }` directly (the event the source
 * returned, not a stream frame). Non-string entries and malformed payloads
 * yield `[]`.
 */
export function extractTraceActivityIds(payload: unknown): string[] {
  if (!payload || typeof payload !== 'object') return []
  const ids = (payload as Record<string, unknown>).trace_ids
  if (!Array.isArray(ids)) return []
  return ids.filter((id): id is string => typeof id === 'string')
}

interface SharedFeed {
  listeners: Set<(traceIds: string[]) => void>
  stop: () => void
}

/**
 * One handler and one observer per client, however many surfaces listen.
 * The list, the groups and the strip each subscribe; registering an
 * observer per subscriber made the engine deliver every event once per
 * observer, and `on()` fans each delivery out to every listener of the
 * function id, so each surface saw each event three times.
 */
const feeds = new WeakMap<EngineClient, SharedFeed>()

function openFeed(client: EngineClient): SharedFeed {
  const listeners = new Set<(traceIds: string[]) => void>()
  const off = client.on(TRACE_ACTIVITY_FN, (payload: unknown) => {
    const ids = extractTraceActivityIds(payload)
    if (ids.length === 0) return
    for (const listener of [...listeners]) listener(ids)
  })
  // `on()` registers under `<fn>::<browserId>`; the observer targets that id.
  const target = `${TRACE_ACTIVITY_FN}::${client.browserId}`
  let offObserver: () => void
  try {
    offObserver = client.observe(ON_SPAN_FN, target)
  } catch (error) {
    off()
    throw error
  }
  return {
    listeners,
    stop: () => {
      off()
      try {
        offObserver()
      } catch {
        // SDK already disposed; nothing to do.
      }
    },
  }
}

/**
 * Subscribe to the engine's global span activity: `onTraceIds` receives the
 * batch of trace ids whose (non-internal) spans landed in each coalesce
 * window. Subscribers on one client share a single observer. Returns a
 * cleanup that drops this subscriber, and the observer with the last one.
 */
export function startTraceActivityFeed(
  client: EngineClient,
  onTraceIds: (traceIds: string[]) => void,
): () => void {
  let feed = feeds.get(client)
  if (!feed) {
    feed = openFeed(client)
    feeds.set(client, feed)
  }
  const shared = feed
  // A wrapper, so one callback subscribed twice still counts twice.
  const listener = (ids: string[]) => onTraceIds(ids)
  shared.listeners.add(listener)
  let active = true
  return () => {
    if (!active) return
    active = false
    shared.listeners.delete(listener)
    if (shared.listeners.size > 0) return
    if (feeds.get(client) === shared) feeds.delete(client)
    shared.stop()
  }
}
