// Pure helpers for the TRACES tab "Group by" affordance.
//
// The server-side aggregation (`engine::traces::group_by`) returns
// `TraceGroup[]`; this module formats and classifies that data for the
// UI without re-implementing any grouping logic. Extracted from the
// route component so it's testable in isolation when the console grows
// test infrastructure.

import type { TraceGroup } from '../api/traces'
import type { TraceListItem } from '../hooks/useTraceData'

/**
 * Preset span attributes the TRACES tab can group by — the identity keys
 * iii components stamp into OTel baggage (which copies to span attributes
 * unconditionally; the key conventions live in the engine's traces API).
 */
export const GROUP_BY_PRESETS = [
  'iii.message.id',
  'iii.session.id',
  'iii.function.id',
] as const

export type GroupByPreset = (typeof GROUP_BY_PRESETS)[number]

/**
 * 'none' | a preset | any other attribute key (custom grouping — e.g. an
 * `iii.tag.*` trace tag). The engine groups by whatever key it's given.
 */
export type GroupByOption = 'none' | GroupByPreset | (string & {})

/** The trace-tag namespace (see the SDK BaggageSpanProcessor prefixes). */
export const TRACE_TAG_PREFIX = 'iii.tag.'

/**
 * Human-readable label for the dropdown. Custom attributes render their
 * key, with the `iii.tag.` namespace shortened to `tag: <key>`.
 */
export function groupByLabel(option: GroupByOption): string {
  switch (option) {
    case 'none':
      return 'no grouping'
    case 'iii.message.id':
      return 'group by message'
    case 'iii.session.id':
      return 'group by session'
    case 'iii.function.id':
      return 'group by function'
    default:
      return option.startsWith(TRACE_TAG_PREFIX)
        ? `group by tag: ${option.slice(TRACE_TAG_PREFIX.length)}`
        : `group by ${option}`
  }
}

/**
 * The display attribute the engine should resolve per group
 * (`label_attribute`): id-keyed groupings get their human-readable
 * companion — session name for sessions, the harness's message-preview
 * tag for messages. Value-keyed groupings (function id, custom tags)
 * are already readable.
 */
export function defaultLabelAttribute(
  option: GroupByOption,
): string | undefined {
  switch (option) {
    case 'iii.session.id':
      return 'iii.session.name'
    case 'iii.message.id':
      return 'iii.tag.message'
    default:
      return undefined
  }
}

/**
 * Format the group's metadata into the inline summary the row shows, e.g.
 * "12 traces, 40 spans, across 1.42s, 1 error". The duration is the time
 * the group's traces span, first start to last end — labelled, since a
 * bare "36.82s" read as a trace duration.
 *
 * `sampleSize` is set when the groups were built from the newest N
 * traces rather than all of them: the count then says it is a share of
 * that sample ("306 of 500 sampled"), not a total.
 */
export function summarizeGroup(group: TraceGroup, sampleSize?: number): string {
  const count = (n: number, one: string, many: string) =>
    `${n.toLocaleString('en-US')} ${n === 1 ? one : many}`
  const traces =
    sampleSize === undefined
      ? count(group.trace_ids.length, 'trace', 'traces')
      : `${group.trace_ids.length.toLocaleString('en-US')} of ${sampleSize.toLocaleString('en-US')} sampled`
  return [
    traces,
    count(group.span_count, 'span', 'spans'),
    `across ${formatDurationMs(group.duration_ms)}`,
    count(group.error_count, 'error', 'errors'),
  ].join(', ')
}

/** The "Function" preset. */
export const FUNCTION_GROUP_BY = 'iii.function.id'

/**
 * A group the page built from list rows rather than took from
 * `engine::traces::group_by`: it carries its member rows, so expanding it
 * needs no second read.
 */
export interface ListTraceGroup extends TraceGroup {
  rows: TraceListItem[]
}

/**
 * Whether the grouped view must be built from the trace LIST instead of the
 * engine's `group_by` aggregate. Two cases:
 *
 * - Function. `group_by` files a trace under EVERY span carrying the
 *   attribute, and `iii.function.id` is stamped on the spans of nested
 *   calls, never on a trace's root (the root of `shop::checkout` carries no
 *   attributes at all; its `shop::stock`, `shop::shipping` and
 *   `durable::publish` children do). So the aggregate grouped traces under
 *   their CHILD functions and the top-level ones got no group. What a user
 *   means by "group by function" is the function the trace RAN — its root —
 *   and only list rows know that.
 * - A search or filter is active. `group_by` takes none of them, so the
 *   grouped view ignored the search box while the header counted the
 *   search's matches. The list takes every filter.
 */
export function groupsFromList(
  groupBy: GroupByOption,
  narrowed: boolean,
): boolean {
  if (groupBy === 'none') return false
  return groupBy === FUNCTION_GROUP_BY || narrowed
}

/**
 * The function a trace ran: the row's `function_id` when the engine
 * reports one, else the root span's name without the `execute ` verb the
 * SDK puts in front of it.
 */
export function traceRootFunction(row: TraceListItem): string | null {
  if (row.functionId) return row.functionId
  const name = row.rootOperation.trim()
  const executed = /^execute\s+(.+)$/i.exec(name)
  return (executed ? executed[1] : name) || null
}

/** A row's value for the grouped attribute, or null when it has none. */
export function rowGroupValue(
  row: TraceListItem,
  attribute: string,
): string | null {
  if (attribute === FUNCTION_GROUP_BY) return traceRootFunction(row)
  const value = row.traceTags?.[attribute] ?? row.attributes?.[attribute]
  return value == null || value === '' ? null : String(value)
}

/**
 * Group list rows by one attribute, in `TraceGroup`'s shape so the grouped
 * view renders both sources alike. A trace sits in exactly one group (the
 * engine aggregate can file one trace under several), so the group counts
 * add up to the traces grouped. `error_count` counts failed traces — rows
 * carry no per-span error counts.
 */
export function groupTraceRows(
  rows: readonly TraceListItem[],
  attribute: string,
  labelAttribute?: string,
): ListTraceGroup[] {
  const groups = new Map<string, ListTraceGroup>()
  // Newest row first, so the first label seen per group is the newest —
  // the engine's rule, which lets a renamed session show its new name.
  const ordered = [...rows].sort((a, b) => b.startTime - a.startTime)
  for (const row of ordered) {
    const value = rowGroupValue(row, attribute)
    if (value === null) continue
    const end = row.endTime ?? row.startTime
    let group = groups.get(value)
    if (!group) {
      group = {
        value,
        label: null,
        trace_ids: [],
        span_count: 0,
        first_seen_ms: row.startTime,
        last_seen_ms: end,
        duration_ms: 0,
        error_count: 0,
        rows: [],
      }
      groups.set(value, group)
    }
    if (!group.label && labelAttribute) {
      const label = row.traceTags?.[labelAttribute]
      if (label) group.label = label
    }
    group.rows.push(row)
    group.trace_ids.push(row.traceId)
    group.span_count += row.spanCount
    group.first_seen_ms = Math.min(group.first_seen_ms, row.startTime)
    group.last_seen_ms = Math.max(group.last_seen_ms, end)
    if (row.status === 'error') group.error_count += 1
  }
  return [...groups.values()].map((group) => ({
    ...group,
    duration_ms: Math.round(group.last_seen_ms - group.first_seen_ms),
  }))
}

/**
 * Display string for the group's heading: the engine-resolved label
 * (session name / message preview) when present, else the raw grouped
 * value. Hides the wildcard sentinel behind a friendlier label.
 */
export function groupHeading(group: TraceGroup, option: GroupByOption): string {
  if (group.value === '*' && option === 'iii.session.id') {
    return 'all sessions (wildcard)'
  }
  if (group.label) return group.label
  return group.value
}

/**
 * True when the heading is a raw opaque id (no label resolved) — the row
 * renders it in the faint style so readable headings stand out.
 */
export function groupHeadingIsOpaque(
  group: TraceGroup,
  option: GroupByOption,
): boolean {
  if (group.label) return false
  return option === 'iii.session.id' || option === 'iii.message.id'
}

/**
 * The order the grouped list renders: newest group first by `first_seen_ms`,
 * ties broken by the grouped value. The engine sorts by `first_seen_ms`
 * alone over a hash map, so two groups whose first spans share a
 * millisecond — sessions spawned together, parallel agents — come back in
 * a different order on every refetch, and the rows swapped places about
 * once a second under activity (MOT-4621). Returns the input when it is
 * already in order, so memos downstream hold.
 */
export function orderTraceGroups(
  groups: readonly TraceGroup[],
): readonly TraceGroup[] {
  const sorted = [...groups].sort(
    (a, b) => b.first_seen_ms - a.first_seen_ms || (a.value < b.value ? -1 : 1),
  )
  return sorted.every((group, index) => group === groups[index])
    ? groups
    : sorted
}

function formatDurationMs(ms: number): string {
  if (ms < 1) return '<1ms'
  if (ms < 1_000) return `${Math.round(ms)}ms`
  if (ms < 60_000) return `${(ms / 1_000).toFixed(2)}s`
  const seconds = Math.round(ms / 1_000)
  const m = Math.floor(seconds / 60)
  const s = seconds % 60
  return `${m}m${s}s`
}

/**
 * Heuristic: tells the caller whether `engine::traces::group_by` is
 * unavailable in this engine deploy (older version, or
 * `iii-observability` not configured). Used so the dropdown can hide
 * itself gracefully rather than surfacing an error.
 *
 * Matches the engine's `function_not_found` error_code. Earlier versions
 * of this helper also matched bare `group_by` and `404` substrings,
 * which was too broad — a legitimate "failed to group_by: timeout"
 * would have been silently swallowed.
 */
export function isGroupByUnavailable(err: unknown): boolean {
  const message = err instanceof Error ? err.message : String(err)
  return /function[_ ]not[_ ]found/i.test(message)
}
