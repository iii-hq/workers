// Trace filter bar, on shadcn.
//
// Layout: one toolbar row — the saved-views chip (and the session scope
// chip), the search field, the group-by chip, a "Filters" popover trigger
// with a count badge, the active filters as removable chips — and, pushed
// to the end, the page's stats (quiet; their word labels fold into tooltips
// in a narrow pane). Two things are prominent: the search and the Filters
// trigger. Views and Group by are quiet 28px chips (ghost until one is
// active, then a soft fill), so the row reads as one search and one filter
// button with two small modifiers beside them rather than four equal
// dropdowns. The first INLINE_CHIP_LIMIT active filters show as chips in
// the row; the rest fold behind a "+N" menu, so the row stays a row instead
// of growing a second line of chips. The advanced filters (status, time
// range, sort, duration, worker, operation, display, attributes) live
// inside the popover.
//
// Behaviors preserved:
//   • Worker and Operation apply on a short debounce while typing (and at
//     once on blur/Enter), like every other control in the popover; `*`
//     in them matches any text (see `engineTextPattern`).
//   • Min/max duration validation: an inverted range is swapped in the
//     fields themselves, negatives are rejected.
//   • Group-by switching (server-side aggregation).
//   • Status filtering (ok / error / unset / all).
//   • Sort by column + asc/desc.
//   • Time range presets.
//   • Attribute key/value editor (via AttributesFilter).
//   • Active-filter chips for one-click removal.
//   • Stats summary (global total, current-page errors and average).

import {
  AlertTriangle,
  ArrowUp,
  Hash,
  Search,
  SlidersHorizontal,
  Timer,
  X,
  XCircle,
} from '@iii-workers/icons'
import { useEffect, useMemo, useReducer, useState } from 'react'
import type { TraceFilterState } from '../hooks/useTraceFilters'
import type { GroupByOption } from '../lib/groupTraces'
import { validateDurationRange } from '../lib/traceFilters'
import { Button } from '../ui/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '../ui/shadcn/dropdown-menu'
import { Input } from '../ui/shadcn/input'
import { Popover, PopoverContent, PopoverTrigger } from '../ui/shadcn/popover'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '../ui/shadcn/select'
import { Tabs, TabsList, TabsTrigger } from '../ui/shadcn/tabs'
import { cn } from '../ui/utils'
import { AttributesFilter } from './AttributesFilter'
import { GroupByPicker } from './GroupByPicker'

export interface TraceFiltersProps {
  filters: TraceFilterState
  onFilterChange: (key: keyof TraceFilterState, value: unknown) => void
  onClear: () => void
  validationWarnings?: {
    durationSwapped?: boolean
    timeRangeSwapped?: boolean
  }
  onClearWarnings?: () => void
  isLoading?: boolean
  searchQuery?: string
  onSearchChange?: (value: string) => void
  stats?: {
    totalTraces: number
    pageTraceCount: number
    errorCount: number
    avgDuration: number
  }
  /**
   * The stats still describe the previous question while the list loads
   * the answer to a new one (page, sort, search, filter): they stay on
   * screen, dimmed, instead of reading "0 Traces".
   */
  statsStale?: boolean
  /**
   * Rows the live list is holding back while the user reads it (see
   * index.tsx). Rendered as one more segment of the stats block — a quiet
   * "N new" next to the counts rather than anything over the rows — that
   * lands them on click.
   */
  heldNew?: HeldNewTraces
  /** Rendered first in the control row (the saved-views dropdown). */
  leading?: React.ReactNode
  /**
   * Attribute keys observed on loaded traces (row attributes + trace tags),
   * offered as group-by suggestions. Grouping accepts ANY key — these just
   * make the known ones one click.
   */
  attributeKeySuggestions?: string[]
}

const TIME_RANGE_PRESETS: Array<{ label: string; ms: number | null }> = [
  { label: 'All time', ms: null },
  { label: 'Last 15 minutes', ms: 15 * 60 * 1000 },
  { label: 'Last hour', ms: 60 * 60 * 1000 },
  { label: 'Last 6 hours', ms: 6 * 60 * 60 * 1000 },
  { label: 'Last 24 hours', ms: 24 * 60 * 60 * 1000 },
  { label: 'Last 7 days', ms: 7 * 24 * 60 * 60 * 1000 },
]

const SORT_BY_OPTIONS: Array<{
  label: string
  value: 'start_time' | 'duration' | 'service_name'
}> = [
  { label: 'Start time', value: 'start_time' },
  { label: 'Duration', value: 'duration' },
  { label: 'Worker name', value: 'service_name' },
]

type StatusValue = 'all' | 'ok' | 'error' | 'unset'

const STATUS_OPTIONS: Array<{ value: StatusValue; label: string }> = [
  { value: 'all', label: 'All' },
  { value: 'ok', label: 'OK' },
  { value: 'error', label: 'Error' },
  { value: 'unset', label: 'Unset' },
]

const LABEL_MODE_OPTIONS: Array<{
  value: NonNullable<TraceFilterState['labelMode']>
  label: string
}> = [
  { value: 'function', label: 'Function name' },
  { value: 'span-name', label: 'Span name' },
  { value: 'attribute', label: 'Attribute value' },
]

// --- Temp Inputs Reducer ---
interface TempInputsState {
  tempWorkerName: string
  tempOperationName: string
  tempMinDuration: string
  tempMaxDuration: string
}

type TempInputsAction =
  | { type: 'SET_WORKER_NAME'; payload: string }
  | { type: 'SET_OPERATION_NAME'; payload: string }
  | { type: 'SET_MIN_DURATION'; payload: string }
  | { type: 'SET_MAX_DURATION'; payload: string }
  | { type: 'CLEAR_DURATION' }
  | { type: 'CLEAR_WORKER_NAME' }
  | { type: 'CLEAR_OPERATION_NAME' }
  | {
      type: 'SYNC_FROM_FILTERS'
      payload: {
        workerName?: string
        operationName?: string
        minDurationMs?: number | null
        maxDurationMs?: number | null
      }
    }

function tempInputsReducer(
  state: TempInputsState,
  action: TempInputsAction,
): TempInputsState {
  switch (action.type) {
    case 'SET_WORKER_NAME':
      return { ...state, tempWorkerName: action.payload }
    case 'SET_OPERATION_NAME':
      return { ...state, tempOperationName: action.payload }
    case 'SET_MIN_DURATION':
      return { ...state, tempMinDuration: action.payload }
    case 'SET_MAX_DURATION':
      return { ...state, tempMaxDuration: action.payload }
    case 'CLEAR_DURATION':
      return { ...state, tempMinDuration: '', tempMaxDuration: '' }
    case 'CLEAR_WORKER_NAME':
      return { ...state, tempWorkerName: '' }
    case 'CLEAR_OPERATION_NAME':
      return { ...state, tempOperationName: '' }
    case 'SYNC_FROM_FILTERS':
      return {
        tempWorkerName: action.payload.workerName || '',
        tempOperationName: action.payload.operationName || '',
        tempMinDuration: action.payload.minDurationMs?.toString() || '',
        tempMaxDuration: action.payload.maxDurationMs?.toString() || '',
      }
    default:
      return state
  }
}

function formatDurationMs(ms: number | undefined): string {
  if (!ms) return '—'
  if (ms < 1) return '<1ms'
  if (ms < 1000) return `${Math.round(ms)}ms`
  return `${(ms / 1000).toFixed(2)}s`
}

function currentTimeRangeIndex(filters: TraceFilterState): number {
  if (!filters.startTime || !filters.endTime) return 0
  const diff = filters.endTime - filters.startTime
  const idx = TIME_RANGE_PRESETS.findIndex((p) => p.ms === diff)
  return idx === -1 ? 0 : idx
}

/** A field in the filters popover: a quiet label over its control. */
function Field({
  label,
  className,
  children,
  htmlFor,
}: {
  label: string
  className?: string
  children: React.ReactNode
  htmlFor?: string
}) {
  return (
    <div className={cn('flex min-w-0 flex-col gap-1', className)}>
      <label
        htmlFor={htmlFor}
        className="text-xs font-medium text-muted-foreground"
      >
        {label}
      </label>
      {children}
    </div>
  )
}

/** A group of fields inside the popover, parted from the next by a hairline. */
function FieldSection({
  title,
  children,
}: {
  title: string
  children: React.ReactNode
}) {
  return (
    <section
      className="flex flex-col gap-3 border-b border-border px-4 py-3 last:border-b-0"
      aria-label={title}
    >
      {children}
    </section>
  )
}

const INPUT = 'h-8 rounded-md text-sm'
/** Worker and Operation apply this long after the last keystroke — long
 *  enough not to query on every letter, short enough to read as live. */
export const TEXT_FILTER_APPLY_MS = 400
const SELECT_TRIGGER = 'h-8 w-full rounded-md text-sm'
const TABS_LIST = 'h-8 w-full rounded-md p-0.5'
const TAB = 'h-7 rounded-[5px] px-2 text-xs'

export function SearchInput({
  searchQuery,
  onSearchChange,
  className,
}: {
  searchQuery: string
  onSearchChange?: (value: string) => void
  className?: string
}) {
  return (
    <div className={cn('relative', className)}>
      <Search
        className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground"
        aria-hidden
      />
      <Input
        type="search"
        value={searchQuery}
        onChange={(e) => onSearchChange?.(e.target.value)}
        placeholder="Search traces"
        aria-label="search traces"
        className="h-8 rounded-lg bg-muted/50 pr-8 pl-8 text-sm [&::-webkit-search-cancel-button]:hidden"
      />
      {searchQuery ? (
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          onClick={() => onSearchChange?.('')}
          aria-label="clear search"
          className="absolute top-1/2 right-1 -translate-y-1/2 text-muted-foreground"
        >
          <X />
        </Button>
      ) : null}
    </div>
  )
}

export interface HeldNewTraces {
  /** held rows that will show once landed */
  count: number
  /** more arrived than the count can prove (it is read off one page):
   *  the segment says "50+ new" instead of capping at the page size */
  more?: boolean
  /** on a later page the segment offers the latest traces on page 1 */
  onPage1: boolean
  onShow: () => void
}

/** A stat in the toolbar: a glyph, the number in mono, a quiet label. */
function Stat({
  icon,
  value,
  label,
  shortLabel,
  title,
  tone,
}: {
  icon: React.ReactNode
  value: string
  label: string
  /** the word a narrow toolbar shows (default: `label`) */
  shortLabel?: string
  title?: string
  tone?: 'alert'
}) {
  return (
    <div
      className={cn(
        'flex items-center gap-1 whitespace-nowrap text-[11px]',
        tone === 'alert' ? 'text-alert-strong' : 'text-muted-foreground',
      )}
      title={title ?? label}
    >
      {icon}
      <span
        className={cn(
          'font-mono tabular-nums',
          tone === 'alert' ? 'text-alert-strong' : 'text-foreground',
        )}
      >
        {value}
      </span>
      {/* A narrow toolbar shows a short word instead of none: at 390 and
          520 px the numbers alone read as "32,596 ⊗ 0 ⏲ 23ms", which says
          nothing about what they count. The full label stays for screen
          readers and in the tooltip. */}
      <span className="sr-only @[44rem]:not-sr-only">{label}</span>
      <span aria-hidden className="@[44rem]:hidden">
        {shortLabel ?? label}
      </span>
    </div>
  )
}

export function StatsBlock({
  stats,
  heldNew,
  stale,
}: {
  stats: TraceFiltersProps['stats']
  heldNew?: HeldNewTraces
  stale?: boolean
}) {
  if (!stats) return null
  const held = heldNew && heldNew.count > 0 ? heldNew : null
  const heldCount = held
    ? `${held.count.toLocaleString('en-US')}${held.more ? '+' : ''}`
    : ''
  return (
    <div
      className={cn(
        'flex h-8 items-center gap-2.5 font-inter transition-opacity duration-[var(--motion-duration-fast)] @[44rem]:gap-3',
        stale && 'opacity-50',
      )}
      aria-busy={stale || undefined}
      data-trace-stats-stale={stale || undefined}
    >
      {held ? (
        <Button
          type="button"
          variant="secondary"
          size="xs"
          onClick={held.onShow}
          data-trace-list-held={held.count}
          className="rounded-md"
          title={
            held.onPage1
              ? `${heldCount} new ${held.count === 1 && !held.more ? 'trace' : 'traces'} waiting. The list holds while you read it; show them at the top`
              : 'new traces arrived — show the latest on page 1'
          }
          aria-label={
            held.onPage1
              ? `show ${heldCount} new ${held.count === 1 && !held.more ? 'trace' : 'traces'}`
              : 'show the latest traces on page 1'
          }
        >
          <ArrowUp data-icon="inline-start" aria-hidden />
          {held.onPage1 ? (
            <>
              <span className="font-mono tabular-nums">{heldCount}</span>
              <span>new</span>
            </>
          ) : (
            <span>latest</span>
          )}
        </Button>
      ) : null}
      <Stat
        icon={<Hash className="size-4" aria-hidden />}
        value={stats.totalTraces.toLocaleString('en-US')}
        label="Traces"
        title={`${stats.pageTraceCount.toLocaleString('en-US')} traces on this page, ${stats.totalTraces.toLocaleString('en-US')} total matching traces`}
      />
      <Stat
        icon={<XCircle className="size-4" aria-hidden />}
        value={String(stats.errorCount)}
        label="Page errors"
        shortLabel="Errors"
        tone={stats.errorCount > 0 ? 'alert' : undefined}
      />
      <Stat
        icon={<Timer className="size-4" aria-hidden />}
        value={formatDurationMs(stats.avgDuration)}
        label="Page avg"
        shortLabel="Avg"
      />
    </div>
  )
}

interface ActiveFilter {
  key: string
  /** the chip's quiet prefix: `status`, `worker`, `hidden`… */
  name: string
  /** the chip's value, in the foreground */
  value: string
  onRemove?: () => void
}

function FilterChip({
  filter,
  onRemove,
}: {
  filter: ActiveFilter
  onRemove: () => void
}) {
  return (
    <span
      className="inline-flex h-6 max-w-[14rem] min-w-0 items-center gap-1 rounded-md border border-border bg-background pl-2 text-xs"
      data-active-filter={filter.key}
    >
      <span className="shrink-0 text-muted-foreground">{filter.name}</span>
      <span
        className="truncate font-medium text-foreground"
        title={filter.value}
      >
        {filter.value}
      </span>
      <button
        type="button"
        onClick={onRemove}
        aria-label={`remove ${filter.name}: ${filter.value}`}
        className="mr-0.5 flex size-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
      >
        <X className="size-4" aria-hidden />
      </button>
    </span>
  )
}

/** Active filters shown as chips in the toolbar row before the rest fold. */
const INLINE_CHIP_LIMIT = 2

/**
 * The active filters past INLINE_CHIP_LIMIT, behind a quiet "+N" — each
 * row removes its filter, and "Clear all" closes the list.
 */
function FilterOverflowMenu({
  filters,
  onRemove,
  onClear,
}: {
  filters: ActiveFilter[]
  onRemove: (filter: ActiveFilter) => void
  onClear: () => void
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            type="button"
            variant="ghost"
            size="xs"
            className="rounded-md font-mono text-muted-foreground tabular-nums"
            aria-label={`${filters.length} more active ${filters.length === 1 ? 'filter' : 'filters'}`}
            data-active-filter-overflow={filters.length}
          />
        }
      >
        +{filters.length}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-64">
        <DropdownMenuGroup>
          {filters.map((filter) => (
            <DropdownMenuItem
              key={filter.key}
              closeOnClick={false}
              onClick={() => onRemove(filter)}
              aria-label={`remove ${filter.name}: ${filter.value}`}
              data-active-filter={filter.key}
            >
              <span className="shrink-0 text-muted-foreground">
                {filter.name}
              </span>
              <span className="min-w-0 flex-1 truncate" title={filter.value}>
                {filter.value}
              </span>
              <X
                className="size-4 shrink-0 text-muted-foreground"
                aria-hidden
              />
            </DropdownMenuItem>
          ))}
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuItem onClick={onClear}>Clear all</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

export function TraceFilters({
  filters,
  onFilterChange,
  onClear,
  validationWarnings,
  onClearWarnings,
  isLoading,
  searchQuery = '',
  onSearchChange,
  stats,
  statsStale,
  leading,
  heldNew,
  attributeKeySuggestions = [],
}: TraceFiltersProps) {
  const [tempInputs, dispatchTempInputs] = useReducer(tempInputsReducer, {
    tempWorkerName: filters.workerName || '',
    tempOperationName: filters.operationName || '',
    tempMinDuration: filters.minDurationMs?.toString() || '',
    tempMaxDuration: filters.maxDurationMs?.toString() || '',
  })
  const {
    tempWorkerName,
    tempOperationName,
    tempMinDuration,
    tempMaxDuration,
  } = tempInputs

  const [prevFilters, setPrevFilters] = useState({
    workerName: filters.workerName,
    operationName: filters.operationName,
    minDurationMs: filters.minDurationMs,
    maxDurationMs: filters.maxDurationMs,
  })

  if (
    prevFilters.workerName !== filters.workerName ||
    prevFilters.operationName !== filters.operationName ||
    prevFilters.minDurationMs !== filters.minDurationMs ||
    prevFilters.maxDurationMs !== filters.maxDurationMs
  ) {
    setPrevFilters({
      workerName: filters.workerName,
      operationName: filters.operationName,
      minDurationMs: filters.minDurationMs,
      maxDurationMs: filters.maxDurationMs,
    })
    dispatchTempInputs({
      type: 'SYNC_FROM_FILTERS',
      payload: {
        workerName: filters.workerName,
        operationName: filters.operationName,
        minDurationMs: filters.minDurationMs,
        maxDurationMs: filters.maxDurationMs,
      },
    })
  }

  // Display: label-attribute key is typed then applied on blur/Enter, like
  // the other text filters (but simple enough not to join the reducer).
  const [tempLabelAttribute, setTempLabelAttribute] = useState(
    filters.labelAttribute ?? '',
  )
  const [prevLabelAttribute, setPrevLabelAttribute] = useState(
    filters.labelAttribute,
  )
  if (prevLabelAttribute !== filters.labelAttribute) {
    setPrevLabelAttribute(filters.labelAttribute)
    setTempLabelAttribute(filters.labelAttribute ?? '')
  }
  const applyLabelAttribute = () => {
    onFilterChange('labelAttribute', tempLabelAttribute.trim() || undefined)
  }

  const applyWorker = () => {
    onFilterChange('workerName', tempWorkerName || undefined)
  }
  const applyOperation = () => {
    onFilterChange('operationName', tempOperationName || undefined)
  }
  // Worker and Operation used to apply only on Enter or blur, with nothing
  // saying so: typing a name and waiting left the list unfiltered while
  // every other control in the popover applied at once. They now apply a
  // moment after the last keystroke; Enter and blur still apply at once.
  useEffect(() => {
    if ((tempWorkerName || undefined) === filters.workerName) return
    const timer = setTimeout(
      () => onFilterChange('workerName', tempWorkerName || undefined),
      TEXT_FILTER_APPLY_MS,
    )
    return () => clearTimeout(timer)
  }, [tempWorkerName, filters.workerName, onFilterChange])
  useEffect(() => {
    if ((tempOperationName || undefined) === filters.operationName) return
    const timer = setTimeout(
      () => onFilterChange('operationName', tempOperationName || undefined),
      TEXT_FILTER_APPLY_MS,
    )
    return () => clearTimeout(timer)
  }, [tempOperationName, filters.operationName, onFilterChange])

  // Duration applies as you type too, like Worker and Operation (it used
  // to wait for blur: a typed max sat unapplied while the field kept focus,
  // Escape dropped it, and a cleared field stayed applied). What the
  // fields show is what applies; a value that can't apply — negative, or
  // min above max — is flagged on the field and the last good range stays.
  const durationRange = useMemo(
    () => validateDurationRange(tempMinDuration, tempMaxDuration),
    [tempMinDuration, tempMaxDuration],
  )
  const durationError =
    durationRange.minError ?? durationRange.maxError ?? durationRange.rangeError
  const durationApplied =
    durationRange.min === (filters.minDurationMs ?? null) &&
    durationRange.max === (filters.maxDurationMs ?? null)
  const applyDuration = () => {
    if (!durationRange.valid || durationApplied) return
    onFilterChange('minDurationMs', durationRange.min)
    onFilterChange('maxDurationMs', durationRange.max)
  }
  useEffect(() => {
    if (!durationRange.valid || durationApplied) return
    const timer = setTimeout(() => {
      onFilterChange('minDurationMs', durationRange.min)
      onFilterChange('maxDurationMs', durationRange.max)
    }, TEXT_FILTER_APPLY_MS)
    return () => clearTimeout(timer)
  }, [durationRange, durationApplied, onFilterChange])

  // Closing the popover (Escape, a click outside) settles every typed
  // field at once: what can apply applies now, and a duration that can't
  // goes back to the range in force, so reopening never shows a value the
  // list is not using.
  const settleTypedFields = () => {
    if ((tempWorkerName || undefined) !== filters.workerName) applyWorker()
    if ((tempOperationName || undefined) !== filters.operationName) {
      applyOperation()
    }
    if (durationRange.valid) applyDuration()
    else {
      dispatchTempInputs({
        type: 'SET_MIN_DURATION',
        payload: filters.minDurationMs?.toString() ?? '',
      })
      dispatchTempInputs({
        type: 'SET_MAX_DURATION',
        payload: filters.maxDurationMs?.toString() ?? '',
      })
    }
  }

  const handleTimeRangeChange = (presetIndex: number) => {
    const preset = TIME_RANGE_PRESETS[presetIndex]
    if (!preset) return
    if (preset.ms === null) {
      onFilterChange('startTime', null)
      onFilterChange('endTime', null)
      return
    }
    const now = Date.now()
    onFilterChange('startTime', now - preset.ms)
    onFilterChange('endTime', now)
  }

  const handleEnterApply = (
    e: React.KeyboardEvent<HTMLInputElement>,
    handler: () => void,
  ) => {
    if (e.key === 'Enter') handler()
  }

  const removeFilter = (key: string) => {
    switch (key) {
      case 'status':
        onFilterChange('status', null)
        break
      case 'workerName':
        onFilterChange('workerName', undefined)
        dispatchTempInputs({ type: 'CLEAR_WORKER_NAME' })
        break
      case 'operationName':
        onFilterChange('operationName', undefined)
        dispatchTempInputs({ type: 'CLEAR_OPERATION_NAME' })
        break
      case 'duration':
        onFilterChange('minDurationMs', null)
        onFilterChange('maxDurationMs', null)
        dispatchTempInputs({ type: 'CLEAR_DURATION' })
        break
      case 'timeRange':
        onFilterChange('startTime', null)
        onFilterChange('endTime', null)
        break
      case 'attributes':
        onFilterChange('attributes', undefined)
        break
      case 'sortBy':
        onFilterChange('sortBy', 'start_time')
        break
      case 'sortOrder':
        onFilterChange('sortOrder', 'desc')
        break
      case 'display':
        onFilterChange('labelMode', 'function')
        onFilterChange('labelAttribute', undefined)
        setTempLabelAttribute('')
        break
    }
  }

  const unhideFunction = (fn: string) => {
    onFilterChange(
      'hiddenFunctions',
      (filters.hiddenFunctions ?? []).filter((f) => f !== fn),
    )
  }

  const activeFilters: ActiveFilter[] = []
  if (filters.status) {
    activeFilters.push({ key: 'status', name: 'status', value: filters.status })
  }
  if (filters.workerName) {
    activeFilters.push({
      key: 'workerName',
      name: 'worker',
      value: filters.workerName,
    })
  }
  if (filters.operationName) {
    activeFilters.push({
      key: 'operationName',
      name: 'operation',
      value: filters.operationName,
    })
  }
  if (filters.minDurationMs || filters.maxDurationMs) {
    const parts: string[] = []
    if (filters.minDurationMs) parts.push(`≥ ${filters.minDurationMs}ms`)
    if (filters.maxDurationMs) parts.push(`≤ ${filters.maxDurationMs}ms`)
    activeFilters.push({
      key: 'duration',
      name: 'duration',
      value: parts.join(' · '),
    })
  }
  if (filters.startTime && filters.endTime) {
    const diff = filters.endTime - filters.startTime
    const preset = TIME_RANGE_PRESETS.find((p) => p.ms === diff)
    activeFilters.push({
      key: 'timeRange',
      name: 'time',
      value: preset ? preset.label.toLowerCase() : 'custom range',
    })
  }
  if (filters.attributes && filters.attributes.length > 0) {
    activeFilters.push({
      key: 'attributes',
      name: 'attributes',
      value:
        filters.attributes.length === 1
          ? `${filters.attributes[0][0]} = ${filters.attributes[0][1]}`
          : `${filters.attributes.length} set`,
    })
  }
  // Sort is not a filter: it narrows nothing, so it adds no chip and no
  // count to the Filters badge (it read "Filters 1 · 1 active" with every
  // trace still listed). The popover shows the sort in force.
  if (filters.labelMode && filters.labelMode !== 'function') {
    activeFilters.push({
      key: 'display',
      name: 'display',
      value:
        filters.labelMode === 'attribute'
          ? filters.labelAttribute || 'attribute'
          : 'span name',
    })
  }
  for (const fn of filters.hiddenFunctions ?? []) {
    activeFilters.push({
      key: `hidden:${fn}`,
      name: 'hidden',
      value: fn,
      onRemove: () => unhideFunction(fn),
    })
  }

  const statusValue: StatusValue = (filters.status ?? 'all') as StatusValue
  const groupByValue = (filters.groupBy ?? 'none') as GroupByOption
  const sortOrderValue = filters.sortOrder ?? 'desc'
  const advancedFilterCount = activeFilters.length
  const inlineFilters = activeFilters.slice(0, INLINE_CHIP_LIMIT)
  const overflowFilters = activeFilters.slice(INLINE_CHIP_LIMIT)
  const removeActive = (filter: ActiveFilter) =>
    filter.onRemove ? filter.onRemove() : removeFilter(filter.key)

  const [popoverOpen, setPopoverOpen] = useState(false)
  const showDurationSwapped = !!validationWarnings?.durationSwapped

  // Hide validation warnings automatically once the underlying values
  // stop being suspect. The parent surfaces a manual dismiss button too.
  useEffect(() => {
    if (!validationWarnings) return
    if (
      !validationWarnings.durationSwapped &&
      !validationWarnings.timeRangeSwapped
    ) {
      onClearWarnings?.()
    }
  }, [validationWarnings, onClearWarnings])

  return (
    <div
      className="@container flex flex-col gap-2 font-inter"
      data-testid="trace-filters"
    >
      {(showDurationSwapped || validationWarnings?.timeRangeSwapped) && (
        <div
          role="status"
          className="flex items-center gap-2 rounded-xl border border-warn/30 bg-warn-muted px-3 py-1.5 text-xs text-warn-strong"
        >
          <AlertTriangle className="size-4 shrink-0" aria-hidden />
          <span className="flex-1">
            Values corrected:{' '}
            {showDurationSwapped && 'min and max duration were swapped. '}
            {validationWarnings?.timeRangeSwapped &&
              'start and end time were swapped.'}
          </span>
          {onClearWarnings && (
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              onClick={onClearWarnings}
              aria-label="dismiss warning"
            >
              <X />
            </Button>
          )}
        </div>
      )}

      {/* The toolbar: views, search, group-by, filters and their active
          chips, then the stats. It wraps only as a last resort, in a pane
          too narrow for the row. */}
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5">
        {leading}

        <SearchInput
          searchQuery={searchQuery}
          onSearchChange={onSearchChange}
          // A row of its own on a phone: squeezed beside Group by and
          // Filters it showed "Search trac".
          className="min-w-[9rem] flex-1 basis-full @md:basis-0 @3xl:max-w-[30rem]"
        />

        <GroupByPicker
          value={groupByValue}
          onChange={(next) => onFilterChange('groupBy', next)}
          suggestions={attributeKeySuggestions}
        />

        <Popover
          open={popoverOpen}
          onOpenChange={(open) => {
            if (!open) settleTypedFields()
            setPopoverOpen(open)
          }}
        >
          <PopoverTrigger
            render={
              <Button
                type="button"
                variant="secondary"
                className="rounded-lg"
                aria-label="more filters"
                data-trace-filters-trigger
              />
            }
          >
            <SlidersHorizontal data-icon="inline-start" />
            Filters
            {advancedFilterCount > 0 ? (
              <span className="ml-0.5 inline-flex h-4 min-w-4 items-center justify-center rounded-sm bg-foreground px-1 font-mono text-[11px] font-medium text-background tabular-nums">
                {advancedFilterCount}
              </span>
            ) : null}
          </PopoverTrigger>
          <PopoverContent
            align="start"
            collisionPadding={8}
            className="w-[min(32rem,calc(100vw-1rem))] gap-0 rounded-lg p-0"
          >
            <div className="flex h-10 items-center gap-2 border-b border-border pr-2 pl-4">
              <span className="text-sm font-semibold text-foreground">
                Filters
              </span>
              {advancedFilterCount > 0 ? (
                <span className="text-xs text-muted-foreground">
                  {advancedFilterCount} active
                </span>
              ) : null}
              <Button
                type="button"
                variant="ghost"
                size="xs"
                onClick={onClear}
                disabled={advancedFilterCount === 0}
                className="ml-auto rounded-md text-muted-foreground"
              >
                Clear all
              </Button>
            </div>

            <div className="max-h-[min(70dvh,40rem)] overflow-y-auto overscroll-contain">
              <FieldSection title="Scope">
                <Field label="Status">
                  <Tabs
                    value={statusValue}
                    onValueChange={(next) =>
                      onFilterChange(
                        'status',
                        next === 'all' ? null : (next as StatusValue),
                      )
                    }
                  >
                    <TabsList className={TABS_LIST}>
                      {STATUS_OPTIONS.map((option) => (
                        <TabsTrigger
                          key={option.value}
                          value={option.value}
                          className={TAB}
                        >
                          {option.label}
                        </TabsTrigger>
                      ))}
                    </TabsList>
                  </Tabs>
                </Field>

                <div className="grid grid-cols-1 gap-3 @sm:grid-cols-2">
                  <Field label="Time range">
                    <Select
                      value={String(currentTimeRangeIndex(filters))}
                      onValueChange={(value) =>
                        handleTimeRangeChange(
                          Number.parseInt(String(value), 10),
                        )
                      }
                      items={TIME_RANGE_PRESETS.map((preset, i) => ({
                        value: String(i),
                        label: preset.label,
                      }))}
                    >
                      <SelectTrigger
                        className={SELECT_TRIGGER}
                        aria-label="time range"
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent className="rounded-lg">
                        {TIME_RANGE_PRESETS.map((preset, i) => (
                          <SelectItem key={preset.label} value={String(i)}>
                            {preset.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </Field>

                  <Field label="Sort">
                    <div className="flex gap-1.5">
                      <Select
                        value={filters.sortBy ?? 'start_time'}
                        onValueChange={(value) =>
                          onFilterChange(
                            'sortBy',
                            value as 'start_time' | 'duration' | 'service_name',
                          )
                        }
                        items={SORT_BY_OPTIONS}
                      >
                        <SelectTrigger
                          className={cn(SELECT_TRIGGER, 'min-w-0 flex-1')}
                          aria-label="sort by"
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent className="rounded-lg">
                          {SORT_BY_OPTIONS.map((opt) => (
                            <SelectItem key={opt.value} value={opt.value}>
                              {opt.label}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                      <Tabs
                        value={sortOrderValue}
                        onValueChange={(next) =>
                          onFilterChange('sortOrder', next as 'asc' | 'desc')
                        }
                      >
                        <TabsList
                          className="h-8 rounded-md p-0.5"
                          aria-label="sort order"
                        >
                          <TabsTrigger value="desc" className={TAB}>
                            Desc
                          </TabsTrigger>
                          <TabsTrigger value="asc" className={TAB}>
                            Asc
                          </TabsTrigger>
                        </TabsList>
                      </Tabs>
                    </div>
                  </Field>
                </div>
              </FieldSection>

              <FieldSection title="Match">
                <div className="grid grid-cols-1 gap-3 @sm:grid-cols-2">
                  <Field label="Worker" htmlFor="trace-filter-worker">
                    <Input
                      id="trace-filter-worker"
                      type="text"
                      placeholder="e.g. iii-node, api-*"
                      value={tempWorkerName}
                      onChange={(e) =>
                        dispatchTempInputs({
                          type: 'SET_WORKER_NAME',
                          payload: e.target.value,
                        })
                      }
                      onBlur={applyWorker}
                      onKeyDown={(e) => handleEnterApply(e, applyWorker)}
                      aria-describedby="trace-filter-match-hint"
                      className={INPUT}
                    />
                  </Field>

                  <Field label="Operation" htmlFor="trace-filter-operation">
                    <Input
                      id="trace-filter-operation"
                      type="text"
                      placeholder="e.g. shop::*, checkout"
                      value={tempOperationName}
                      onChange={(e) =>
                        dispatchTempInputs({
                          type: 'SET_OPERATION_NAME',
                          payload: e.target.value,
                        })
                      }
                      onBlur={applyOperation}
                      onKeyDown={(e) => handleEnterApply(e, applyOperation)}
                      aria-describedby="trace-filter-match-hint"
                      className={INPUT}
                    />
                  </Field>
                </div>
                <p
                  id="trace-filter-match-hint"
                  className="-mt-1 text-xs text-muted-foreground"
                >
                  Matches part of the name. * matches any text.
                </p>

                <Field label="Duration">
                  <div className="flex items-center gap-1.5">
                    <Input
                      type="number"
                      inputMode="decimal"
                      min={0}
                      step="any"
                      placeholder="min"
                      aria-label="minimum duration in milliseconds"
                      aria-invalid={
                        !!(durationRange.minError || durationRange.rangeError)
                      }
                      aria-describedby={
                        durationError
                          ? 'trace-filter-duration-error'
                          : undefined
                      }
                      value={tempMinDuration}
                      onChange={(e) =>
                        dispatchTempInputs({
                          type: 'SET_MIN_DURATION',
                          payload: e.target.value,
                        })
                      }
                      onBlur={applyDuration}
                      onKeyDown={(e) => handleEnterApply(e, applyDuration)}
                      className={cn(INPUT, 'font-mono tabular-nums')}
                    />
                    <span className="shrink-0 text-xs text-muted-foreground">
                      to
                    </span>
                    <Input
                      type="number"
                      inputMode="decimal"
                      min={0}
                      step="any"
                      placeholder="max"
                      aria-label="maximum duration in milliseconds"
                      aria-invalid={
                        !!(durationRange.maxError || durationRange.rangeError)
                      }
                      aria-describedby={
                        durationError
                          ? 'trace-filter-duration-error'
                          : undefined
                      }
                      value={tempMaxDuration}
                      onChange={(e) =>
                        dispatchTempInputs({
                          type: 'SET_MAX_DURATION',
                          payload: e.target.value,
                        })
                      }
                      onBlur={applyDuration}
                      onKeyDown={(e) => handleEnterApply(e, applyDuration)}
                      className={cn(INPUT, 'font-mono tabular-nums')}
                    />
                    <span className="shrink-0 text-xs text-muted-foreground">
                      ms
                    </span>
                  </div>
                  {durationError ? (
                    <p
                      id="trace-filter-duration-error"
                      role="alert"
                      className="text-xs text-alert-strong"
                    >
                      {durationError}. The list keeps the last valid range.
                    </p>
                  ) : null}
                </Field>
              </FieldSection>

              <FieldSection title="Display">
                <div className="grid grid-cols-1 gap-3 @sm:grid-cols-2">
                  <Field label="Label rows by">
                    <Select
                      value={filters.labelMode ?? 'function'}
                      onValueChange={(value) =>
                        onFilterChange(
                          'labelMode',
                          value as TraceFilterState['labelMode'],
                        )
                      }
                      items={LABEL_MODE_OPTIONS}
                    >
                      <SelectTrigger
                        className={SELECT_TRIGGER}
                        aria-label="label rows by"
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent className="rounded-lg">
                        {LABEL_MODE_OPTIONS.map((opt) => (
                          <SelectItem key={opt.value} value={opt.value}>
                            {opt.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </Field>
                  {filters.labelMode === 'attribute' ? (
                    <Field
                      label="Attribute key"
                      htmlFor="trace-filter-label-attribute"
                    >
                      <Input
                        id="trace-filter-label-attribute"
                        type="text"
                        placeholder="e.g. iii.tag.message"
                        value={tempLabelAttribute}
                        onChange={(e) => setTempLabelAttribute(e.target.value)}
                        onBlur={applyLabelAttribute}
                        onKeyDown={(e) =>
                          handleEnterApply(e, applyLabelAttribute)
                        }
                        className={cn(INPUT, 'font-mono')}
                      />
                    </Field>
                  ) : null}
                </div>
              </FieldSection>

              <FieldSection title="Attributes">
                <Field label="Span attributes">
                  <AttributesFilter
                    value={filters.attributes || []}
                    onChange={(attrs) =>
                      onFilterChange(
                        'attributes',
                        attrs.length > 0 ? attrs : undefined,
                      )
                    }
                  />
                </Field>
              </FieldSection>
            </div>
          </PopoverContent>
        </Popover>

        {/* Active filter chips, inline; the rest fold behind "+N". */}
        {activeFilters.length > 0 && (
          <div className="flex min-w-0 items-center gap-1.5">
            {isLoading && (
              <span
                aria-hidden
                className="mr-0.5 size-1.5 shrink-0 rounded-full bg-ok live-dot"
              />
            )}
            {inlineFilters.map((filter) => (
              <FilterChip
                key={filter.key}
                filter={filter}
                onRemove={() => removeActive(filter)}
              />
            ))}
            {overflowFilters.length > 0 ? (
              <FilterOverflowMenu
                filters={overflowFilters}
                onRemove={removeActive}
                onClear={onClear}
              />
            ) : (
              <Button
                type="button"
                variant="ghost"
                size="xs"
                onClick={onClear}
                className="rounded-md text-muted-foreground"
              >
                Clear all
              </Button>
            )}
          </div>
        )}

        {stats ? (
          <div className="ml-auto">
            <StatsBlock stats={stats} heldNew={heldNew} stale={statsStale} />
          </div>
        ) : null}
      </div>
    </div>
  )
}
