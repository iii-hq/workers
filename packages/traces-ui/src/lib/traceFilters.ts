// Pure filter-param building for the TRACES tab.
//
// Extracted from `useTraceFilters` so the range-swap validation logic
// (auto-fix min > max and startTime > endTime) is testable without a
// React render. The hook calls this and surfaces the warnings via a
// state effect.

import type { TracesFilterParams } from '../api/traces'
import type { TraceListItem } from '../hooks/useTraceData'
import type { TraceFilterState } from '../hooks/useTraceFilters'
import { SESSION_ID_ATTR } from './followTurn'

export interface FilterValidationWarnings {
  durationSwapped?: boolean
  timeRangeSwapped?: boolean
}

export interface BuiltFilterParams {
  params: TracesFilterParams
  warnings: FilterValidationWarnings
}

/**
 * The text the engine matches for a Worker or Operation pattern.
 *
 * The engine's `name` and `service_name` filters are case-insensitive
 * SUBSTRING matches with no wildcard syntax: `shop::*` was sent as is and
 * matched nothing, because no name contains a literal `*` (measured live:
 * `shop::checkout` → 3,552 traces, `shop::*` → 0). Since a plain pattern
 * already matches anywhere in the name, a glob's stars only mark where the
 * other text may sit — so a pattern with one run of literal text
 * (`shop::*`, `*checkout`, `*github*`, `post /api/*`) is exactly a
 * substring match on that text. A pattern with several runs
 * (`execute *github`) can only send one; the longest is the most selective,
 * and the list is a superset of the glob's strict answer. Returns
 * `undefined` for a pattern that is only stars or blank — no filter.
 */
export function engineTextPattern(
  pattern: string | undefined | null,
): string | undefined {
  if (!pattern) return undefined
  const runs = pattern
    .split('*')
    .map((run) => run.trim())
    .filter((run) => run.length > 0)
  if (runs.length === 0) return undefined
  // Runs are trimmed at their ends only, so `post /api/*` still sends the
  // space between the verb and the path.
  let longest = runs[0]
  for (const run of runs) if (run.length > longest.length) longest = run
  return longest
}

export interface DurationRange {
  /** the bound to apply (null: none) — only meaningful when `valid` */
  min: number | null
  max: number | null
  /** what is wrong with each field, in the field's own words */
  minError?: string
  maxError?: string
  /** both bounds parse but min is above max */
  rangeError?: string
  /** nothing to flag: the range can be applied as is */
  valid: boolean
}

function parseDurationField(
  text: string,
  name: 'Min' | 'Max',
): {
  value: number | null
  error?: string
} {
  const trimmed = text.trim()
  if (trimmed === '') return { value: null }
  // `Number` takes what a number field can hold, `1e3` included (= 1000).
  const value = Number(trimmed)
  if (!Number.isFinite(value)) {
    return { value: null, error: `${name} must be a number` }
  }
  if (value < 0) return { value: null, error: `${name} must be 0 or more` }
  return { value }
}

/**
 * Read the Duration fields as the range to apply, or say what stops it.
 * The fields apply as you type, so nothing is corrected behind the user's
 * back any more: a negative value or a min above max is FLAGGED on the
 * field and not applied (the old blur-time swap rewrote both fields while
 * they were being typed, e.g. max became `500100`). Sub-millisecond values
 * are kept; the engine filters on them.
 */
export function validateDurationRange(
  minText: string,
  maxText: string,
): DurationRange {
  const min = parseDurationField(minText, 'Min')
  const max = parseDurationField(maxText, 'Max')
  const rangeError =
    min.value !== null && max.value !== null && min.value > max.value
      ? 'Min must not be more than max'
      : undefined
  return {
    min: min.value,
    max: max.value,
    minError: min.error,
    maxError: max.error,
    rangeError,
    valid: !min.error && !max.error && !rangeError,
  }
}

/**
 * Where pages 2+ read from once the user leaves page 1 (see
 * `snapshotPinFor`). `endMs` bounds the list (only traces that started at
 * or before it). `above` is set for newest-first lists: the rows page 1
 * showed, which pages 2+ continue below instead of counting from the top.
 */
export interface SnapshotPin {
  endMs: number
  above: ReadonlySet<string> | null
}

/**
 * Pin a list request to its snapshot. Paging works by position in a list
 * that keeps growing, so under live load page 2 used to show traces NEWER
 * than page 1 and repeat its rows (QA). Bounding at page 1's NEWEST row
 * wasn't enough: traces land seconds after they start, so ones older than
 * that row kept arriving and pushed page 1's tail onto page 2 (10 repeats,
 * measured). Newest-first lists therefore continue below page 1's OLDEST
 * row, counting from there (`offset` less page 1's rows); the rows page 1
 * showed are dropped from the answer by the caller (`above`), since rows
 * sharing that last millisecond read on both sides of the bound. A
 * narrower user time range wins.
 */
export function withSnapshotPin(
  params: TracesFilterParams,
  pin: SnapshotPin | null,
): TracesFilterParams {
  if (pin === null) return params
  const end =
    params.end_time != null ? Math.min(params.end_time, pin.endMs) : pin.endMs
  if (pin.above === null) return { ...params, end_time: end }
  return {
    ...params,
    end_time: end,
    offset: Math.max(0, (params.offset ?? 0) - pin.above.size),
  }
}

/**
 * The snapshot to pin when leaving page 1. Newest-first by start time:
 * below the oldest row on screen (rounded up, as the engine compares whole
 * milliseconds), so page 2 starts exactly where the rows the user saw end,
 * even when the list was holding still on an older answer. Any other order
 * has no such row; the moment of leaving is the snapshot.
 */
export function snapshotPinFor(
  rows: readonly { traceId: string; startTime: number }[],
  sortBy: TracesFilterParams['sort_by'],
  sortOrder: TracesFilterParams['sort_order'],
  now: number,
): SnapshotPin {
  if (
    (sortBy ?? 'start_time') === 'start_time' &&
    sortOrder !== 'asc' &&
    rows.length > 0
  ) {
    let oldest = Number.POSITIVE_INFINITY
    for (const row of rows) if (row.startTime < oldest) oldest = row.startTime
    return {
      endMs: Math.ceil(oldest),
      above: new Set(rows.map((row) => row.traceId)),
    }
  }
  return { endMs: now, above: null }
}

/**
 * A matcher for the FULL glob when the engine can only take part of it.
 * The engine matches one substring; a pattern with several runs of text
 * (`que*zzz`) used to send only the longest run, so `que*zzz` listed every
 * `queue::on-message` trace. The page now checks the whole pattern — each
 * run in order, any text between — against the row's operation and
 * function names. Returns null when the engine's match is already exact
 * (no star, or one run of text). Case-insensitive, like the engine.
 */
export function globRowMatcher(
  pattern: string | undefined | null,
): ((texts: readonly (string | undefined)[]) => boolean) | null {
  if (!pattern) return null
  const runs = pattern
    .split('*')
    .map((run) => run.trim())
    .filter((run) => run.length > 0)
  if (runs.length < 2) return null
  const escapeRun = (run: string) => run.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const glob = new RegExp(runs.map(escapeRun).join('.*'), 'i')
  return (texts) => texts.some((text) => text != null && glob.test(text))
}

/**
 * Convert the UI's `TraceFilterState` into the engine's
 * `TracesFilterParams` shape (camelCase → snake_case).
 *
 * Range validation:
 * - When both `minDurationMs` and `maxDurationMs` are set and min > max,
 *   the values are swapped and `warnings.durationSwapped = true`.
 * - When both `startTime` and `endTime` are set and start > end, the
 *   values are swapped and `warnings.timeRangeSwapped = true`.
 * - Single-bounded ranges (only min OR only max set) pass through
 *   unchanged without warnings.
 *
 * Empty / null / undefined fields are not emitted on the output —
 * downstream the engine treats missing fields as "no filter".
 *
 * Pagination is NOT included here; the hook adds offset/limit on top.
 */
export function buildFilterParams(
  filters: TraceFilterState,
): BuiltFilterParams {
  const params: TracesFilterParams = {}
  const warnings: FilterValidationWarnings = {}

  const workerText = engineTextPattern(filters.workerName)
  if (workerText) params.service_name = workerText
  const operationText = engineTextPattern(filters.operationName)
  if (operationText) {
    params.name = operationText
    params.search_all_spans = true
  }
  if (filters.status != null) params.status = filters.status

  // Negative bounds match nothing a trace can take; a saved view or an
  // older state may still carry one, so drop it rather than send it.
  const minDurationMs =
    filters.minDurationMs != null && filters.minDurationMs >= 0
      ? filters.minDurationMs
      : null
  const maxDurationMs =
    filters.maxDurationMs != null && filters.maxDurationMs >= 0
      ? filters.maxDurationMs
      : null
  if (minDurationMs != null && maxDurationMs != null) {
    if (minDurationMs > maxDurationMs) {
      params.min_duration_ms = maxDurationMs
      params.max_duration_ms = minDurationMs
      warnings.durationSwapped = true
    } else {
      params.min_duration_ms = minDurationMs
      params.max_duration_ms = maxDurationMs
    }
  } else {
    if (minDurationMs != null) params.min_duration_ms = minDurationMs
    if (maxDurationMs != null) params.max_duration_ms = maxDurationMs
  }

  if (filters.startTime != null && filters.endTime != null) {
    if (filters.startTime > filters.endTime) {
      params.start_time = filters.endTime
      params.end_time = filters.startTime
      warnings.timeRangeSwapped = true
    } else {
      // Every range the page has is "the last hour", counted from when it was
      // picked: what starts after that belongs to it, too.
      params.start_time = filters.startTime
    }
  } else {
    if (filters.startTime != null) params.start_time = filters.startTime
    if (filters.endTime != null) params.end_time = filters.endTime
  }

  if (filters.attributes && filters.attributes.length > 0) {
    params.attributes = filters.attributes
  }
  if (filters.sortBy) params.sort_by = filters.sortBy
  if (filters.sortOrder) params.sort_order = filters.sortOrder

  return { params, warnings }
}

/**
 * Layer the automatic active-session scope onto built filter params.
 *
 * The session identity attributes (`iii.session.id`) live on WORKER child
 * spans, never on a trace's root — a roots-only attribute filter matches
 * nothing (verified against a live engine: 0 rows without
 * `search_all_spans`, the session's real traces with it). So the scope
 * rides the same wire shape as text search: match across all spans, and
 * the engine still returns one compact summary per matching trace. Appended
 * after any user attribute filters, so both apply.
 */
export function withSessionScope(
  params: TracesFilterParams,
  sessionId: string | null,
): TracesFilterParams {
  if (!sessionId) return params
  return {
    ...params,
    attributes: [
      ...(params.attributes ?? []),
      [SESSION_ID_ATTR, sessionId] as [string, string],
    ],
    search_all_spans: true,
  }
}

/**
 * Move hidden root functions into the engine query so server pagination and
 * `total` describe the same visible result set as the list. Both attribute
 * spellings are supported because iii spans may carry the OTel-standard
 * `faas.invoked_name` or the engine-specific `function_id` fallback.
 */
export function withHiddenFunctionExclusions(
  params: TracesFilterParams,
  hiddenFunctions: readonly string[] | undefined,
): TracesFilterParams {
  if (!hiddenFunctions || hiddenFunctions.length === 0) return params
  return {
    ...params,
    exclude_attributes: [
      ...(params.exclude_attributes ?? []),
      ...hiddenFunctions.flatMap((functionId) => [
        ['faas.invoked_name', functionId] as [string, string],
        ['function_id', functionId] as [string, string],
      ]),
    ],
  }
}

/**
 * Count of "non-default" filters active on a state. Used by the UI
 * to render a badge next to the filter button.
 *
 * Defaults considered:
 * - sort never counts: it narrows nothing
 * - status === null (no count)
 * - other fields: count if present / non-empty
 */
export function countActiveFilters(filters: TraceFilterState): number {
  let count = 0
  if (filters.workerName) count++
  if (filters.operationName) count++
  if (filters.status != null) count++
  if (filters.minDurationMs !== null) count++
  if (filters.maxDurationMs !== null) count++
  if (filters.startTime !== null) count++
  if (filters.endTime !== null) count++
  if (filters.attributes && filters.attributes.length > 0) count++
  if (filters.hiddenFunctions && filters.hiddenFunctions.length > 0) count++
  if (filters.labelMode && filters.labelMode !== 'function') count++
  return count
}

/**
 * The client half of the Worker and Operation globs (see
 * `globRowMatcher`): a row filter for the patterns the engine could only
 * take part of, or null when the engine's answer is already exact.
 * Operation checks the row's root span name and function id; Worker its
 * worker. A multi-part Operation pattern therefore matches the trace's
 * ROOT — the engine's part matched any span, the page only has the root.
 */
export function rowPatternFilter(
  operation: string | undefined | null,
  worker: string | undefined | null,
): ((row: TraceListItem) => boolean) | null {
  const op = globRowMatcher(operation)
  const wk = globRowMatcher(worker)
  if (!op && !wk) return null
  return (row) =>
    (!op || op([row.rootOperation, row.functionId])) &&
    (!wk || wk([row.workers[0]]))
}
