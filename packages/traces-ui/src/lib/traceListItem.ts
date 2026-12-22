// Pure mapping from an OTel `StoredSpan` (server shape) to a
// `TraceListItem` (UI view-model used by the flat-list view in the
// TRACES tab). Extracted from `useTraceData` so a porter can run the
// same mapping in non-React contexts (e.g. tests, server-side render,
// a different SDK transport that emits the same span shape).

import type { StoredSpan, TraceSummary } from '../api/traces'
import type { TraceListItem } from '../hooks/useTraceData'
import { isPendingSpan, toMs } from './traceTransform'

/**
 * Normalize a span's attributes to a flat object.
 *
 * The engine emits attributes in two shapes depending on the encoder:
 * - Array of `[key, value]` tuples (newer protobuf-derived shape)
 * - Plain object (older JSON shape)
 *
 * Returns a fresh object so callers can mutate freely. Non-array,
 * non-object inputs (null, undefined) return `{}` rather than throwing.
 */
export function normalizeSpanAttributes(
  attrs: StoredSpan['attributes'] | Record<string, unknown> | undefined,
): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  if (!attrs) return out
  if (Array.isArray(attrs)) {
    for (const item of attrs) {
      if (Array.isArray(item) && item.length >= 2) {
        out[String(item[0])] = item[1]
      }
    }
    return out
  }
  if (typeof attrs === 'object') {
    Object.assign(out, attrs)
  }
  return out
}

/**
 * Map one stored span into the flat-list TRACES row view-model.
 *
 * Status normalization: any case variant of "error" maps to 'error';
 * everything else (including 'OK', 'unset', 'UNSET') maps to 'ok'.
 * The flat-list view treats 'unset' as 'ok' because it has no neutral
 * indicator (the session-aggregate view has its own).
 *
 * Function-ID and topic come from OTel semantic attributes:
 * - `faas.invoked_name` is the OTel-standard FaaS function attribute;
 *   `function_id` is the iii-engine-specific fallback.
 * - `messaging.destination.name` is the OTel-standard queue/topic
 *   attribute (set when the span is an enqueue).
 *
 * `spanCount` is always 1 because the flat-list view treats each row
 * as one trace; the engine's aggregate counts live in the
 * group-by/`SessionDetailPanel` path.
 */
export function mapSpanToListItem(span: StoredSpan): TraceListItem {
  // A live (pending) root: the trace just started — no end or duration yet.
  // Row + timeline strip render their running/pulse treatment off 'pending'.
  const pending = isPendingSpan(span)
  const startTime = toMs(span.start_time_unix_nano)
  const endTime = pending ? undefined : toMs(span.end_time_unix_nano)
  const duration = endTime === undefined ? undefined : endTime - startTime
  const attrs = normalizeSpanAttributes(span.attributes)
  const traceOutcome = span.trace_tags?.['iii.tag.outcome']

  const functionId = (attrs['faas.invoked_name'] || attrs.function_id) as
    | string
    | undefined
  const topic = attrs['messaging.destination.name'] as string | undefined

  return {
    traceId: span.trace_id,
    rootOperation: span.name,
    functionId,
    topic,
    status:
      span.status.toLowerCase() === 'error' ||
      traceOutcome === 'failed' ||
      traceOutcome === 'error'
        ? 'error'
        : pending
          ? 'pending'
          : 'ok',
    startTime,
    endTime,
    duration,
    spanCount: 1,
    workers: [span.service_name || 'unknown'],
    attributes: attrs,
    traceTags: span.trace_tags,
  }
}

/** Map the compact `engine::traces::list` contract directly to the row
 *  view-model. Full span payloads are intentionally absent from this path. */
export function mapTraceSummaryToListItem(trace: TraceSummary): TraceListItem {
  const startTime = toMs(trace.start_time_unix_nano)
  const endTime =
    trace.end_time_unix_nano == null
      ? undefined
      : toMs(trace.end_time_unix_nano)
  return {
    traceId: trace.trace_id,
    rootOperation: trace.name,
    functionId: trace.function_id,
    topic: trace.topic,
    status: trace.status,
    startTime,
    endTime,
    duration: endTime === undefined ? undefined : endTime - startTime,
    spanCount: trace.span_count,
    workers: [trace.service_name || 'unknown'],
    attributes: trace.attributes,
    traceTags: trace.trace_tags,
  }
}

/** How a list row is labelled — mirrors `RowLabelConfig` in tracesViews. */
export interface RowLabelConfig {
  mode: 'function' | 'span-name' | 'attribute'
  attribute?: string
}

export interface ResolvedRowLabel {
  /** Faint uppercase prefix (the `enqueue:` treatment). */
  prefix?: string
  /** The prefix is the same on every row (the SDK's `execute` verb): a
   *  narrow row drops it so the name that tells rows apart keeps the room. */
  prefixOptional?: boolean
  text: string
}

/** A root span named `execute <function>`, the SDK's invocation span. */
const EXECUTE_SPAN = /^execute\s+(\S.*)$/

/**
 * Resolve the row's display label for the configured mode.
 *
 * 'attribute' looks the key up in the trace-level tags first (merged by
 * `engine::traces::list` across the whole trace — live-streamed rows don't
 * carry them), then the row span's own attributes, and falls back to the
 * default function labelling when absent so rows never render blank.
 */
export function resolveRowLabel(
  item: TraceListItem,
  label?: RowLabelConfig,
): ResolvedRowLabel {
  if (label?.mode === 'span-name') {
    return { text: item.rootOperation }
  }
  if (label?.mode === 'attribute' && label.attribute) {
    const value =
      item.traceTags?.[label.attribute] ?? item.attributes?.[label.attribute]
    const text = value == null ? '' : String(value)
    if (text.length > 0) return { text }
  }
  if (item.topic) {
    return { prefix: 'enqueue:', text: item.topic }
  }
  if (item.functionId) return { text: item.functionId }
  // Rows without a `function_id` fall back to the root span's name, which
  // for an SDK invocation is `execute shop::checkout`. Every such row shares
  // the verb, and on a phone it pushed the function name — the part that
  // tells rows apart — into the ellipsis ("execute shop::checko…"). The
  // verb becomes the quiet prefix instead, which a narrow row drops.
  const executed = EXECUTE_SPAN.exec(item.rootOperation)
  if (executed) {
    return { prefix: 'execute', prefixOptional: true, text: executed[1] }
  }
  return { text: item.rootOperation }
}

/**
 * Collapse a span list to one representative span per `trace_id` — the root
 * (no parent) when present, else the earliest-started span.
 *
 * Full-span fixtures and legacy `engine::traces::spans` consumers can still
 * need a representative root. The compact `engine::traces::list` contract is
 * already one-row-per-trace and does not use this helper.
 */
export function dedupeToTraceRoots(
  spans: ReadonlyArray<StoredSpan>,
): StoredSpan[] {
  const byTrace = new Map<string, StoredSpan>()
  for (const span of spans) {
    const existing = byTrace.get(span.trace_id)
    if (!existing) {
      byTrace.set(span.trace_id, span)
      continue
    }
    const spanIsRoot = !span.parent_span_id
    const existingIsRoot = !existing.parent_span_id
    if (spanIsRoot && !existingIsRoot) {
      byTrace.set(span.trace_id, span)
    } else if (
      spanIsRoot === existingIsRoot &&
      span.start_time_unix_nano < existing.start_time_unix_nano
    ) {
      byTrace.set(span.trace_id, span)
    }
  }
  return [...byTrace.values()]
}

/**
 * Stable identity fingerprint for a list of TraceListItems. Used by
 * the hook to dedupe back-to-back fetches that return the same rows.
 *
 * Joins all trace IDs in order, plus the row-visible fields that can
 * change for an UNCHANGED set of ids — aggregate status/count/end time and
 * projected attributes/tags can all change as child spans close. An id-only
 * fingerprint would swallow those in-place updates. Earlier versions sampled only
 * first + last + count, which would have missed middle-only churn if
 * the sort order ever flipped. At the 500-trace ceiling the
 * fingerprint stays tens-of-KB — cheap to compare.
 */
export function fingerprintTraceList(
  traces: ReadonlyArray<TraceListItem>,
): string {
  return `${traces.length}:${traces
    .map((trace) => {
      const tags = trace.traceTags
        ? Object.entries(trace.traceTags).flat().join('|')
        : ''
      const attributes = trace.attributes
        ? Object.entries(trace.attributes).flat().join('|')
        : ''
      return [
        trace.traceId,
        trace.status,
        trace.startTime,
        trace.endTime ?? '',
        trace.spanCount,
        trace.functionId ?? '',
        trace.topic ?? '',
        tags,
        attributes,
      ].join('/')
    })
    .join(',')}`
}
