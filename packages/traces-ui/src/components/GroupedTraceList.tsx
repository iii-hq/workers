// Grouped list mode for the TRACES tab (`filters.groupBy !== 'none'`).
//
// Renders the server-side `engine::traces::group_by` aggregation as
// collapsible group rows. Headings prefer the engine-resolved `label`
// (session name via `iii.session.name`, message preview via
// `iii.tag.message`) over the raw grouped value, so message/session groups
// read as text instead of UUIDs. Expanding a group fetches its member
// traces in ONE `engine::traces::list` call via the `trace_ids` filter and
// reuses `TraceListRow`, so selection, labelling, and hide-function all
// behave exactly like the flat list.
//
// The Function preset, and any grouping while a search or filter is active,
// is built from the newest matching LIST rows instead (`groupsFromList`):
// those groups carry their rows, so expanding one needs no second read.

import { ChevronRight, Layers, Loader2 } from '@iii-workers/icons'
import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { useEffect, useRef, useState } from 'react'
import type { TraceGroup } from '../api/traces'
import type { TraceListItem } from '../hooks/useTraceData'
import type { UseTraceGroupsReturn } from '../hooks/useTraceGroups'
import { useTraceSource } from '../host'
import {
  type GroupByOption,
  groupHeading,
  groupHeadingIsOpaque,
  summarizeGroup,
} from '../lib/groupTraces'
import {
  mapTraceSummaryToListItem,
  type RowLabelConfig,
} from '../lib/traceListItem'
import { cn } from '../ui/utils'
import { ListLoadingPill } from './ListLoadingPill'
import { TraceListRow } from './TraceListRow'

const MEMBER_FETCH_LIMIT = 500

interface GroupedTraceListProps {
  attribute: GroupByOption
  showSystem: boolean
  hiddenFunctions?: string[]
  label?: RowLabelConfig
  selectedTraceId: string | null
  onSelectTrace: (traceId: string) => void
  onHideFunction?: (functionId: string) => void
  /** accordion body rendered beneath the selected member row */
  expandedContent?: React.ReactNode
  /**
   * The groups, read by the page (`useTraceGroups`): the page keeps the
   * flat list up, dimmed, until the first groups land.
   */
  groupsState: UseTraceGroupsReturn
}

export function GroupedTraceList({
  attribute,
  showSystem,
  hiddenFunctions,
  label,
  selectedTraceId,
  onSelectTrace,
  onHideFunction,
  expandedContent,
  groupsState,
}: GroupedTraceListProps) {
  const { groups, isLoading, isStale, sample, unavailable } = groupsState
  const [expanded, setExpanded] = useState<Set<string>>(new Set())

  // Selection can arrive from outside the list (follow-live-turn, timeline
  // strip, deep link). The detail accordion only renders under a visible
  // member row, so a collapsed group would swallow it: auto-expand the
  // group(s) containing the selection, then scroll the row into view once
  // the member fetch lands. One-shot per trace id — collapsing the group
  // again while that trace is still selected is respected.
  const autoExpandedForRef = useRef<string | null>(null)
  const revealFrameRef = useRef(0)
  useEffect(() => () => cancelAnimationFrame(revealFrameRef.current), [])
  useEffect(() => {
    if (!selectedTraceId) {
      autoExpandedForRef.current = null
      return
    }
    if (autoExpandedForRef.current === selectedTraceId) return
    const containing = groups.filter((g) =>
      g.trace_ids.includes(selectedTraceId),
    )
    // Groups may still be loading, or a live turn's trace may not be in the
    // aggregation yet — leave the ref unset so the next groups update retries.
    if (containing.length === 0) return
    autoExpandedForRef.current = selectedTraceId
    setExpanded((prev) => {
      if (containing.every((g) => prev.has(g.value))) return prev
      const next = new Set(prev)
      for (const g of containing) next.add(g.value)
      return next
    })
    // Member rows fetch on expansion; poll a few frames for the row to
    // mount (bounded so a failed fetch can't leave a perpetual rAF loop).
    cancelAnimationFrame(revealFrameRef.current)
    const deadline = performance.now() + 3000
    const reveal = () => {
      const row = document.querySelector(
        `[data-trace-row-id="${CSS.escape(selectedTraceId)}"]`,
      )
      if (row) {
        row.scrollIntoView({ block: 'nearest' })
        return
      }
      if (performance.now() > deadline) return
      revealFrameRef.current = requestAnimationFrame(reveal)
    }
    revealFrameRef.current = requestAnimationFrame(reveal)
  }, [selectedTraceId, groups])

  if (unavailable) {
    return (
      <div className="flex flex-col items-center justify-center px-6 py-12 text-center font-inter text-[13px] text-muted-foreground">
        <Layers className="mb-2 size-5" aria-hidden />
        <div className="mb-1 font-medium text-foreground">
          Group-by not available
        </div>
        <div className="max-w-md leading-[1.6]">
          The engine doesn't expose{' '}
          <code className="text-warn-strong">engine::traces::group_by</code>.
          Either the engine is older than the version that introduced it, or the{' '}
          <code className="text-warn-strong">iii-observability</code> worker is
          not configured. Switch grouping back to &quot;No grouping&quot; to use
          the flat trace list.
        </div>
      </div>
    )
  }

  if (isLoading && groups.length === 0) {
    return (
      <div className="flex items-center justify-center gap-2 py-12 font-inter text-[13px] text-muted-foreground">
        <Loader2 className="size-4 animate-spin" aria-hidden />
        Loading groups
      </div>
    )
  }

  if (groups.length === 0 && !isStale) {
    return (
      <div className="flex flex-col items-center justify-center px-6 py-12 text-center font-inter text-[13px] text-muted-foreground">
        <Layers className="mb-2 size-5" aria-hidden />
        <div>
          {sample && sample.total === 0
            ? 'No traces match the search and filters.'
            : 'No traces carry this attribute yet.'}
        </div>
      </div>
    )
  }

  const toggle = (value: string) => {
    setExpanded((prev) => {
      const next = new Set(prev)
      if (next.has(value)) next.delete(value)
      else next.add(value)
      return next
    })
  }

  // A list-built grouping covers the newest GROUP_SAMPLE_LIMIT matches; say
  // so when there are more, so the group counts are not read as totals.
  const partial = sample && sample.total > sample.rows ? sample : null

  return (
    <div className="relative">
      {isStale ? <ListLoadingPill label="Loading groups" /> : null}
      <div
        className={cn(
          'flex flex-col gap-px px-2 transition-opacity duration-[var(--motion-duration-fast)]',
          // The previous search's groups while the new ones load: dimmed and
          // inert, so they never pass for the answer.
          isStale && 'opacity-50',
        )}
        aria-busy={isStale || undefined}
        inert={isStale || undefined}
        data-trace-groups-stale={isStale || undefined}
      >
        {partial ? (
          <p className="px-2 pt-1.5 pb-1 font-inter text-xs text-muted-foreground">
            Grouped from the newest {partial.rows.toLocaleString('en-US')} of{' '}
            {partial.total.toLocaleString('en-US')} matching traces.
          </p>
        ) : null}
        {groups.map((group) => {
          const isExpanded = expanded.has(group.value)
          return (
            <div
              key={`${attribute}:${group.value}`}
              data-trace-group-value={group.value}
              data-trace-group-count={group.trace_ids.length}
              data-trace-group-errors={group.error_count}
            >
              <GroupHeaderRow
                attribute={attribute}
                group={group}
                isExpanded={isExpanded}
                sampleSize={partial?.rows}
                containsSelection={
                  selectedTraceId !== null &&
                  group.trace_ids.includes(selectedTraceId)
                }
                onToggle={() => toggle(group.value)}
              />
              {isExpanded && (
                <GroupMembers
                  attribute={attribute}
                  group={group}
                  showSystem={showSystem}
                  hiddenFunctions={hiddenFunctions}
                  label={label}
                  selectedTraceId={selectedTraceId}
                  onSelectTrace={onSelectTrace}
                  onHideFunction={onHideFunction}
                  expandedContent={expandedContent}
                />
              )}
            </div>
          )
        })}
      </div>
    </div>
  )
}

interface GroupHeaderRowProps {
  attribute: GroupByOption
  group: TraceGroup
  isExpanded: boolean
  /** set when the groups cover only the newest N matching traces */
  sampleSize?: number
  containsSelection: boolean
  onToggle: () => void
}

function GroupHeaderRow({
  attribute,
  group,
  isExpanded,
  sampleSize,
  containsSelection,
  onToggle,
}: GroupHeaderRowProps) {
  const heading = groupHeading(group, attribute)
  const opaque = groupHeadingIsOpaque(group, attribute)
  return (
    <button
      type="button"
      onClick={onToggle}
      aria-expanded={isExpanded}
      className={cn(
        'flex h-9 w-full items-center gap-2 rounded-lg px-2 text-left font-inter transition-colors duration-[var(--motion-duration-fast)] hover:bg-muted/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50',
        containsSelection && 'bg-muted/40',
      )}
      title={`${heading} (${group.trace_ids.length} trace${group.trace_ids.length === 1 ? '' : 's'})`}
    >
      <ChevronRight
        className={cn(
          'size-4 shrink-0 text-muted-foreground transition-transform duration-[var(--motion-duration-control)]',
          isExpanded && 'rotate-90',
        )}
        aria-hidden
      />
      <Layers
        className={cn(
          'size-4 shrink-0',
          group.error_count > 0 ? 'text-alert' : 'text-muted-foreground',
        )}
        aria-hidden
      />
      <span
        className={cn(
          'truncate text-[13px] font-medium',
          opaque ? 'text-muted-foreground' : 'text-foreground',
        )}
      >
        {heading}
      </span>
      <span className="ml-auto shrink-0 font-mono text-[11px] text-muted-foreground tabular-nums">
        {summarizeGroup(group, sampleSize)}
      </span>
    </button>
  )
}

interface GroupMembersProps {
  attribute: GroupByOption
  group: TraceGroup
  showSystem: boolean
  hiddenFunctions?: string[]
  label?: RowLabelConfig
  selectedTraceId: string | null
  onSelectTrace: (traceId: string) => void
  onHideFunction?: (functionId: string) => void
  expandedContent?: React.ReactNode
}

function GroupMembers({
  attribute,
  group,
  showSystem,
  hiddenFunctions,
  label,
  selectedTraceId,
  onSelectTrace,
  onHideFunction,
  expandedContent,
}: GroupMembersProps) {
  const source = useTraceSource()
  const listRows = 'rows' in group ? (group.rows as TraceListItem[]) : null
  // Keyed by group identity + member-count so live growth refetches, while
  // the id list itself rides in via closure (it can be hundreds of entries).
  // The previous rows stay on screen while the grown key loads: without
  // that, every new trace in an expanded group unmounted its rows behind a
  // "loading traces…" spinner and remounted them a moment later.
  const { data, isLoading } = useQuery<TraceListItem[]>({
    queryKey: [
      'traceGroupMembers',
      attribute,
      group.value,
      group.trace_ids.length,
      showSystem,
      label?.mode,
      label?.attribute,
    ],
    queryFn: async () => {
      const { traces } = await source.listTraces({
        trace_ids: group.trace_ids.slice(0, MEMBER_FETCH_LIMIT),
        include_internal: showSystem,
        limit: MEMBER_FETCH_LIMIT,
        attribute_projection:
          label?.mode === 'attribute' && label.attribute
            ? [label.attribute]
            : undefined,
      })
      const rows = traces.map(mapTraceSummaryToListItem)
      rows.sort((a, b) => b.startTime - a.startTime)
      return rows
    },
    placeholderData: keepPreviousData,
    staleTime: 1000,
    // A list-built group arrived with its rows.
    enabled: listRows === null,
  })

  if (isLoading && !data && listRows === null) {
    return (
      <div className="flex items-center gap-2 py-2 pl-8 font-inter text-xs text-muted-foreground">
        <Loader2 className="size-4 animate-spin" aria-hidden />
        Loading traces
      </div>
    )
  }

  const hidden = hiddenFunctions ?? []
  const rows = (listRows ?? data ?? []).filter(
    (t) => !(t.functionId && hidden.includes(t.functionId)),
  )

  if (rows.length === 0) {
    return (
      <div className="py-2 pl-8 font-inter text-xs text-muted-foreground">
        No visible traces in this group.
      </div>
    )
  }

  return (
    <div className="ml-4 border-l border-border pl-2">
      {rows.map((trace) => (
        <div key={trace.traceId} data-trace-row-id={trace.traceId}>
          <TraceListRow
            trace={trace}
            isSelected={selectedTraceId === trace.traceId}
            isNew={false}
            onSelect={() => onSelectTrace(trace.traceId)}
            onAnimationEnd={() => {}}
            label={label}
            onHideFunction={onHideFunction}
          />
          {selectedTraceId === trace.traceId && expandedContent}
        </div>
      ))}
    </div>
  )
}
