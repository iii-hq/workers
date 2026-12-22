import { useQuery } from '@tanstack/react-query'
import { useMemo } from 'react'
import type {
  TraceGroup,
  TracesFilterParams,
  TracesGroupByResponse,
} from '../api/traces'
import { useTraceSource } from '../host'
import type { GroupByOption, ListTraceGroup } from '../lib/groupTraces'
import {
  FUNCTION_GROUP_BY,
  groupTraceRows,
  isGroupByUnavailable,
  orderTraceGroups,
} from '../lib/groupTraces'
import { rowPatternFilter } from '../lib/traceFilters'
import { mapTraceSummaryToListItem } from '../lib/traceListItem'

const DEFAULT_GROUP_LIMIT = 100
const EMPTY_GROUPS: readonly TraceGroup[] = []
/**
 * Rows a list-built grouping reads: the newest this many matching traces.
 * One compact page — the engine pays for the scan, not the page size — and
 * enough that every function or session active lately has its group.
 */
export const GROUP_SAMPLE_LIMIT = 500

export interface UseTraceGroupsOptions {
  /** When 'none', the hook is disabled (no network calls). */
  groupBy: GroupByOption
  /** Include engine-internal spans. */
  includeInternal: boolean
  /**
   * Attribute resolved per group into a human-readable heading (e.g.
   * `iii.session.name` when grouping by `iii.session.id`). See
   * `defaultLabelAttribute` in lib/groupTraces.
   */
  labelAttribute?: string
  /**
   * The list request to group, when the grouping must be built from list
   * rows (`groupsFromList`): the page's filters and search, newest first.
   * `null`/absent: ask `engine::traces::group_by`.
   */
  listParams?: TracesFilterParams | null
  /** The Worker and Operation globs, for the part of them the engine
   *  can't check (see `rowPatternFilter`); list-built groups only. */
  rowPatterns?: { operation?: string; worker?: string }
}

export interface GroupSample {
  /** rows grouped */
  rows: number
  /** traces matching the request */
  total: number
}

export interface UseTraceGroupsReturn {
  groups: readonly (TraceGroup | ListTraceGroup)[]
  isLoading: boolean
  /** The groups answer the previous request while a new one loads. */
  isStale: boolean
  /** Set for list-built groups: how much of the match they cover. */
  sample: GroupSample | null
  /**
   * Set when the engine doesn't expose `engine::traces::group_by` (older
   * deploy or `iii-observability` not running). UI should hide the group
   * view and fall back to the flat list when this is true.
   */
  unavailable: boolean
  refetch: () => void
}

type GroupsAnswer = {
  groups: readonly (TraceGroup | ListTraceGroup)[]
  sample: GroupSample | null
}

/**
 * The grouped view's data: `engine::traces::group_by`'s aggregate, or —
 * for the Function preset and while a search or filter is active — groups
 * built from the newest matching list rows (see `groupsFromList`). Surfaces
 * a soft-failure flag when the aggregate endpoint isn't available so
 * callers can degrade gracefully rather than showing an error pill.
 *
 * The previous groups stay on screen (flagged `isStale`) while a changed
 * search or filter loads, as long as the grouped attribute is the same —
 * a slow scan used to blank the grouped view to "Loading groups".
 */
export function useTraceGroups({
  groupBy,
  includeInternal,
  labelAttribute,
  listParams,
  rowPatterns,
}: UseTraceGroupsOptions): UseTraceGroupsReturn {
  const source = useTraceSource()
  const enabled = groupBy !== 'none'
  const fromList = listParams ?? null

  const { data, isLoading, isPlaceholderData, error, refetch } = useQuery<
    GroupsAnswer,
    Error
  >({
    // `traceGroups` first: `useTraceData`'s activity coalescer invalidates
    // that prefix, which keeps both sources live without polling.
    queryKey: fromList
      ? [
          'traceGroups',
          groupBy,
          'list',
          fromList,
          labelAttribute,
          rowPatterns?.operation,
          rowPatterns?.worker,
        ]
      : ['traceGroups', groupBy, 'aggregate', includeInternal, labelAttribute],
    enabled,
    queryFn: async (): Promise<GroupsAnswer> => {
      if (fromList) {
        const answer = await source.listTraces(fromList)
        const keep = rowPatternFilter(
          rowPatterns?.operation,
          rowPatterns?.worker,
        )
        const mapped = (answer.traces ?? []).map(mapTraceSummaryToListItem)
        const rows = keep ? mapped.filter(keep) : mapped
        return {
          groups: groupTraceRows(rows, groupBy, labelAttribute),
          sample: { rows: mapped.length, total: answer.total },
        }
      }
      const answer: TracesGroupByResponse = await source.groupTraces({
        attribute: groupBy,
        limit: DEFAULT_GROUP_LIMIT,
        include_internal: includeInternal,
        label_attribute: labelAttribute,
      })
      return { groups: answer.groups, sample: null }
    },
    // A new search, filter or attribute: keep the old groups up (dimmed by
    // the caller) until the new ones land, as the flat list does — the
    // grouped view used to blank to "Loading groups" for seconds.
    placeholderData: (previous) => previous,
    refetchInterval: false,
    staleTime: 1000,
    retry: (failureCount, err) => {
      // Don't retry when the endpoint is missing — the UI hides the
      // affordance in that case and waits for the user to switch back
      // to flat-list mode.
      if (isGroupByUnavailable(err)) return false
      return failureCount < 2
    },
  })

  // Deterministic order: the engine's tie order changes call to call.
  // Function groups built from the list sort by name — their first-seen
  // time is the oldest row in the sliding sample, which would reorder the
  // groups as traces arrive.
  const groups = useMemo(() => {
    const raw = data?.groups ?? EMPTY_GROUPS
    if (fromList && groupBy === FUNCTION_GROUP_BY) {
      return [...raw].sort((a, b) =>
        a.value < b.value ? -1 : a.value > b.value ? 1 : 0,
      )
    }
    return orderTraceGroups(raw)
  }, [data, fromList, groupBy])

  return {
    groups,
    isLoading,
    isStale: isPlaceholderData,
    sample: data?.sample ?? null,
    unavailable: !!error && isGroupByUnavailable(error),
    refetch,
  }
}
