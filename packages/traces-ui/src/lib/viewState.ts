import type { ViewType } from '../components/ViewSwitcher'
import type { TracesViewConfig } from './tracesViews'

/**
 * How the page stands, for a host that wants to bring it back: what a person
 * chose, never what the page shows. A time range is a length ("the last
 * hour"), so it is still that when the page comes back.
 */
export interface TracesViewState {
  list: TracesViewConfig
  /** The saved view that is picked; null for all traces. Absent: the one the
   *  settings name, as when the page opens for the first time. */
  viewId?: string | null
  /** The list differs from that view. Without it the view as it is saved
   *  now counts, which may have changed since. */
  modified?: true
  search: string
  detail: ViewType
  /** The trace a person opened, null when they closed the one that was open.
   *  Absent when the page opened one by itself. */
  trace?: string | null
  /** The session whose traces are not singled out any more. */
  allSessionsFor?: string
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
const isText = (value: unknown): value is string => typeof value === 'string'
const isAbsent = (value: unknown) => value === undefined || value === null
const isLength = (value: unknown) =>
  isAbsent(value) || (typeof value === 'number' && Number.isFinite(value))
const isOneOf = (value: unknown, allowed: readonly string[]) =>
  isAbsent(value) || (isText(value) && allowed.includes(value))
const isTextList = (value: unknown): value is string[] =>
  Array.isArray(value) && value.every(isText)

function isList(value: unknown): value is TracesViewConfig {
  if (!isRecord(value) || !isRecord(value.label) || !isRecord(value.filters))
    return false
  const { label, filters } = value
  return (
    isText(value.groupBy) &&
    isTextList(value.hiddenFunctions) &&
    isText(label.mode) &&
    isOneOf(label.mode, ['function', 'span-name', 'attribute']) &&
    [label.attribute, filters.workerName, filters.operationName].every(
      (text) => isAbsent(text) || isText(text),
    ) &&
    isOneOf(filters.status, ['ok', 'error', 'unset']) &&
    [filters.minDurationMs, filters.maxDurationMs, filters.timeRangeMs].every(
      isLength,
    ) &&
    (isAbsent(filters.attributes) ||
      (Array.isArray(filters.attributes) &&
        filters.attributes.every(
          (pair) => isTextList(pair) && pair.length === 2,
        ))) &&
    isOneOf(filters.sortBy, ['start_time', 'duration', 'service_name']) &&
    isOneOf(filters.sortOrder, ['asc', 'desc'])
  )
}

/** A kept state, or undefined for anything else (another version's, damaged). */
export function parseTracesViewState(
  value: unknown,
): TracesViewState | undefined {
  if (!isRecord(value) || !isList(value.list)) return undefined
  const { list, viewId, modified, search, detail, trace, allSessionsFor } =
    value
  return {
    list,
    ...(viewId === undefined ? {} : { viewId: isText(viewId) ? viewId : null }),
    ...(modified === true ? { modified } : {}),
    search: isText(search) ? search : '',
    detail: detail === 'waterfall' ? 'waterfall' : 'timeline',
    ...(isText(trace) || trace === null ? { trace } : {}),
    ...(isText(allSessionsFor) ? { allSessionsFor } : {}),
  }
}
