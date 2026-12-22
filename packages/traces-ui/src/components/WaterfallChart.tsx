/**
 * The waterfall: one row per span, a tree on the left and a bar on the
 * right against a shared time axis — an observability card's trace view.
 *
 * Data flow is unchanged from the previous chart:
 *
 *   props.data → applyHiddenSpanFilters (the funnel menu's selection,
 *   shared with the timeline views) → buildSpanTree → flattenTree
 *   (expand/collapse, engine-routing spans always folded away) →
 *   FlatSpanRow[] → virtualised rows (@tanstack/react-virtual).
 *
 * What a row says: indent rails, a disclosure for parents, a glyph tile in
 * the worker's colour, the span's name and its worker, then the bar. A
 * parent's bar is a hollow track spanning its children; a leaf's bar is a
 * filled gradient in the worker's colour (errors red, a running span
 * striped and still growing). The duration sits just after the bar (or
 * inside its tail, or before it — whichever has the room, measured in
 * pixels; see `waterfallLabel.ts`), the span with the most self time wears
 * the "Most self time" tag, and a live trace carries a playhead at the leading
 * edge of the axis. On a narrow card the span column gives up to half the
 * width and the ruler thins its labels, so names and numbers never overlap.
 *
 * Motion: bars grow in from the left and rows fade up as they mount, each
 * a few milliseconds after the one above (capped, so a long trace is not a
 * slow one). Reduced motion paints everything at rest.
 */

import {
  ArrowDownLeft,
  ArrowUpRight,
  Box,
  ChevronRight,
  ChevronsDown,
  ChevronsUp,
  Inbox,
  Loader2,
  Send,
} from '@iii-workers/icons'
import { useVirtualizer } from '@tanstack/react-virtual'
import { motion, useReducedMotion } from 'motion/react'
import {
  memo,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
} from 'react'
import { slowestBySelfTime } from '../lib/selfTime'
import { formatSpanCount } from '../lib/spanCount'
import type { SpanFilterControls } from '../lib/spanFilters'
import { formatSpanLabel, internalFamilyOf } from '../lib/spanLabel'
import { buildSpanTree, type FlatSpanRow, flattenTree } from '../lib/spanTree'
import { borderOnFill, getWorkerColor, inkOnFill } from '../lib/traceColors'
import type { VisualizationSpan, WaterfallData } from '../lib/traceTransform'
import { formatDuration, getWorkerName } from '../lib/traceUtils'
import { Button } from '../ui/shadcn/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '../ui/shadcn/tooltip'
import { cn } from '../ui/utils'
import { MiddleTruncate } from './MiddleTruncate'
import type { TimelineSpan } from './timeline/layout'
import { SpanFilterMenu } from './timeline/SpanFilterMenu'
import { SpanHoverCard } from './timeline/SpanHoverCard'
import {
  applyHiddenSpanFilters,
  deriveSpanGroups,
  type SpanGroup,
  type SpanGroupKey,
  workerGroupKey,
} from './timeline/spanVisibility'
import { rulerLabelFractions } from './timeline/traceTimelineGeometry'
import { durationLabelWidth, placeDurationLabel } from './waterfallLabel'

interface WaterfallChartProps {
  data: WaterfallData
  onSpanClick: (span: VisualizationSpan) => void
  selectedSpanId?: string | null
  /**
   * Grouping key for the toolbar's span filter (same contract as the
   * timeline views — see `lib/traceTimelineFilters.ts`).
   */
  spanGroupKey?: SpanGroupKey
  /**
   * Selection + mutations behind the toolbar's funnel menu. Owned by the
   * caller so the same selection is shared with the timeline view and
   * persisted (see `hooks/useSpanFilterSelection.ts`). The menu renders
   * only when BOTH this and `spanGroupKey` are provided.
   */
  spanFilter?: SpanFilterControls
  /**
   * Show expand-all / collapse-all. Pass `false` when the trace is still
   * arriving: every change to `data.spans` re-expands the tree, so a
   * collapse taken mid-stream is undone by the next span to land.
   */
  showExpandControls?: boolean
  /** Rendered at the start of the toolbar row (the detail's view switcher). */
  toolbarStart?: ReactNode
  /**
   * Size the rows' scrollport to the rows instead of filling the parent
   * (capped at 60dvh), so a two-span trace isn't followed by a screen of
   * blank card. The parent must not fix the height then.
   */
  fitContent?: boolean
}

const SPAN_COL_WIDTH_KEY = 'iii-span-col-width'
const DEFAULT_SPAN_COL_WIDTH = 300
const MIN_SPAN_COL_WIDTH = 180
const MAX_SPAN_COL_WIDTH = 600
const ROW_HEIGHT = 32
const INDENT = 18
/** Rows stagger their entrance by this much, up to a cap. */
const STAGGER_MS = 14
const STAGGER_CAP = 24
const GRID_TICKS = [0, 25, 50, 75, 100] as const
/** what "Most self time" means, on hover */
const SELF_TIME_HINT =
  'The most time spent in the span itself, not counting its children, among the spans shown'
/** below this span-column width the worker name leaves the row (it stays
 *  in the row's accessible name and the hover card): on a phone it took
 *  the room the span name needed ("s… checkout ii…") */
const COMPACT_SPAN_COL_PX = 220
/** mono 11px advance, for estimating the ruler labels' width */
const TICK_CHAR_PX = 6.7
/** the span column never takes more than this share of a narrow card */
const SPAN_COL_MAX_SHARE = 0.5
const SPAN_COL_FLOOR = 140

/** The glyph a span wears, from its OpenTelemetry kind. */
function kindGlyph(kind: string | undefined) {
  switch (kind?.toLowerCase()) {
    case 'server':
      return { Icon: ArrowDownLeft, label: 'server (handles incoming)' }
    case 'client':
      return { Icon: ArrowUpRight, label: 'client (outgoing call)' }
    case 'producer':
      return { Icon: Send, label: 'producer (sends to queue)' }
    case 'consumer':
      return { Icon: Inbox, label: 'consumer (reads from queue)' }
    default:
      return { Icon: Box, label: 'internal' }
  }
}

interface WaterfallRowProps {
  span: FlatSpanRow
  index: number
  isSelected: boolean
  isExpanded: boolean
  isSlowest: boolean
  /** the bar track's width in px (0 until measured) */
  trackPx: number
  /** a narrow span column: the worker name gives its room to the span's */
  compact: boolean
  reduceMotion: boolean
  onSpanClick: (span: VisualizationSpan) => void
  onToggleExpand: (spanId: string) => void
  onHoverMove: (span: VisualizationSpan, e: React.PointerEvent) => void
  onHoverEnd: (spanId: string) => void
}

const WaterfallRow = memo(function WaterfallRow({
  span,
  index,
  isSelected,
  isExpanded,
  isSlowest,
  trackPx,
  compact,
  reduceMotion,
  onSpanClick,
  onToggleExpand,
  onHoverMove,
  onHoverEnd,
}: WaterfallRowProps) {
  const hasChildren = span.children.length > 0
  const { Icon, label: kindLabel } = kindGlyph(span.kind)
  const name = formatSpanLabel(span)
  const worker = getWorkerName(span)
  const color = getWorkerColor(worker)
  const isError = span.status === 'error'
  const delay = reduceMotion ? 0 : Math.min(index, STAGGER_CAP) * STAGGER_MS
  const left = Math.min(100, Math.max(0, span.start_percent))
  const width = Math.max(0.4, Math.min(100 - left, span.width_percent))
  const duration = `${formatDuration(span.duration_ms)}${span.pending ? '…' : ''}`
  // Where the duration goes, in pixels. The "Most self time" tag is the
  // first thing to give way when nothing has room for both; a warning dot
  // after the span's name then marks the row instead.
  let placement = placeDurationLabel({
    leftPct: left,
    widthPct: width,
    trackPx,
    labelPx: durationLabelWidth(duration, isSlowest),
  })
  let showTag = isSlowest
  if (placement === 'hidden' && isSlowest) {
    showTag = false
    placement = placeDurationLabel({
      leftPct: left,
      widthPct: width,
      trackPx,
      labelPx: durationLabelWidth(duration, false),
    })
  }
  const insideTail = placement === 'inside'
  const ariaLabel = [
    name,
    worker,
    duration,
    isSlowest ? 'most self time' : null,
    isError ? 'error' : null,
  ]
    .filter(Boolean)
    .join(' · ')

  return (
    // biome-ignore lint/a11y/useSemanticElements: the row hosts a nested disclosure <button>; a native <button> cannot contain it
    <div
      role="button"
      tabIndex={0}
      aria-pressed={isSelected}
      aria-label={ariaLabel}
      data-waterfall-span-id={span.span_id}
      className={cn(
        'group/row grid h-full w-full cursor-pointer grid-cols-[var(--span-col-width)_1fr] items-center text-left transition-colors duration-[var(--motion-duration-fast)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50',
        isSelected ? 'bg-muted' : 'hover:bg-muted/50',
      )}
      onClick={() => onSpanClick(span)}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          onSpanClick(span)
        }
      }}
      // Pointer events so a tap (touch) never raises the hover card: it
      // fires an emulated mouseenter and no leave, pinning the card.
      onPointerEnter={(e) => onHoverMove(span, e)}
      onPointerMove={(e) => onHoverMove(span, e)}
      onPointerLeave={() => onHoverEnd(span.span_id)}
    >
      {/* ── the tree column ─────────────────────────────────────────── */}
      <motion.div
        initial={reduceMotion ? false : { opacity: 0, x: -4 }}
        animate={{ opacity: 1, x: 0 }}
        transition={{
          duration: 0.18,
          delay: delay / 1000,
          ease: [0.2, 0, 0, 1],
        }}
        className="flex h-full min-w-0 items-center gap-1.5 pr-3 pl-3"
        style={{ paddingLeft: 12 + span.displayDepth * INDENT }}
      >
        {/* Indent rails: one hairline per ancestor level. */}
        {span.displayDepth > 0 ? (
          <span
            aria-hidden
            className="pointer-events-none absolute inset-y-0 left-0 flex"
            style={{ paddingLeft: 12 + 9 }}
          >
            {Array.from({ length: span.displayDepth }, (_, level) => (
              <span
                // biome-ignore lint/suspicious/noArrayIndexKey: rails are positional
                key={level}
                className="h-full border-l border-border"
                style={{ width: INDENT }}
              />
            ))}
          </span>
        ) : null}

        {hasChildren ? (
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation()
              onToggleExpand(span.span_id)
            }}
            aria-label={isExpanded ? 'collapse span' : 'expand span'}
            aria-expanded={isExpanded}
            className="relative z-10 flex size-5 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-muted-foreground/15 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
          >
            <ChevronRight
              className={cn(
                'size-4 transition-transform duration-[var(--motion-duration-control)] ease-[var(--motion-ease-standard)]',
                isExpanded && 'rotate-90',
              )}
              aria-hidden
            />
          </button>
        ) : (
          <span className="size-5 shrink-0" aria-hidden />
        )}

        {/* The glyph tile: a soft wash of the worker's hue with the icon in
            the hue itself, so the row reads by colour without a solid block
            beside every name. The bars on the right keep the solid fill. */}
        <span
          aria-hidden
          title={kindLabel}
          className="relative z-10 flex size-5 shrink-0 items-center justify-center rounded-md"
          style={{
            backgroundColor: isError
              ? 'var(--color-alert-muted)'
              : `color-mix(in oklab, ${color} 16%, transparent)`,
            color: isError ? 'var(--color-trace-error)' : color,
            boxShadow: isError
              ? undefined
              : `inset 0 0 0 1px color-mix(in oklab, ${color} 28%, transparent)`,
          }}
        >
          <Icon className="size-4" />
        </span>

        <MiddleTruncate
          text={name}
          title={span.name}
          className={cn(
            'relative z-10 text-xs leading-5',
            hasChildren ? 'font-semibold' : 'font-medium',
            isError ? 'text-alert-strong' : 'text-foreground',
          )}
        />
        {/* the worker is the secondary label: it gives way faster than the
            span name when the column is tight */}
        {isSlowest && !showTag ? (
          <span
            aria-hidden
            title={`Most self time. ${SELF_TIME_HINT}`}
            data-self-time-mark
            className="relative z-10 size-1.5 shrink-0 rounded-full bg-warn"
          />
        ) : null}
        {compact ? null : (
          <span className="relative z-10 min-w-0 shrink-[4] truncate text-xs text-muted-foreground">
            {worker}
          </span>
        )}
        {span.pending ? (
          <Loader2
            className="relative z-10 size-4 shrink-0 animate-spin text-warn-strong motion-reduce:animate-none"
            aria-label="running"
          />
        ) : null}
        {span.mergedRouting ? (
          <span
            className="relative z-10 shrink-0 rounded-md bg-muted px-1 font-mono text-[11px] text-muted-foreground"
            title="an engine routing span was folded into this one"
          >
            +1
          </span>
        ) : null}
      </motion.div>

      {/* ── the bar ─────────────────────────────────────────────────── */}
      <div className="relative h-full min-w-0 pr-4">
        <div className="relative h-full">
          <motion.div
            initial={reduceMotion ? false : { scaleX: 0 }}
            animate={{ scaleX: 1 }}
            transition={{
              duration: 0.3,
              delay: delay / 1000,
              ease: [0.2, 0, 0, 1],
            }}
            // 20px tall in the 32px row: a label that flips inside the
            // bar's tail sits inside it with room above and below, instead
            // of straddling a thin line. Solid colour, the timeline's recipe.
            className={cn(
              'absolute top-1/2 h-5 origin-left -translate-y-1/2 rounded-[5px] transition-[box-shadow] duration-[var(--motion-duration-fast)]',
              hasChildren && !isError && 'ring-1 ring-inset ring-border',
              isSelected &&
                'ring-2 ring-foreground ring-offset-1 ring-offset-card',
              !isSelected &&
                'group-hover/row:ring-1 group-hover/row:ring-foreground/40',
              span.pending && 'trace-running',
            )}
            style={{
              left: `${left}%`,
              width: `${width}%`,
              backgroundColor: isError
                ? 'var(--color-trace-error)'
                : hasChildren
                  ? 'color-mix(in oklab, var(--color-ink) 8%, transparent)'
                  : color,
              // A leaf bar wears its hue's `*-800` edge; parents keep the
              // ring-border class, errors stay a plain alert block. A real
              // border (not box-shadow) so the ring utilities still paint.
              border:
                isError || hasChildren
                  ? undefined
                  : `1px solid ${borderOnFill(color)}`,
            }}
          />
          {/* Duration (and the slowest tag) after the bar when the track
              has the room; else inside the bar's tail, inset 12px from the
              end so it clears the selection ring, in the ink that reads on
              the fill (the page ink on a parent's wash, the ramp's
              `worker-ink` on a solid hue); else just before the bar; else
              nowhere — the row's name and the hover card still carry it. */}
          {placement !== 'hidden' ? (
            <span
              aria-hidden
              className={cn(
                'absolute top-1/2 flex -translate-y-1/2 items-center gap-1.5 font-mono text-xs whitespace-nowrap tabular-nums',
                insideTail
                  ? '-translate-x-full pr-3'
                  : placement === 'before'
                    ? '-translate-x-full pr-2'
                    : 'pl-2',
                insideTail
                  ? hasChildren && !isError && 'text-foreground'
                  : isError
                    ? 'text-alert-strong'
                    : span.pending
                      ? 'text-warn-strong'
                      : 'text-muted-foreground',
              )}
              style={{
                left: `${placement === 'before' ? left : left + width}%`,
                color:
                  insideTail && (isError || !hasChildren)
                    ? inkOnFill(isError ? 'var(--color-trace-error)' : color)
                    : undefined,
              }}
            >
              {duration}
              {showTag ? (
                // On the bar the tag needs its own solid ground: the warn
                // wash over an orange worker fill read as orange on orange.
                <span
                  title={SELF_TIME_HINT}
                  className={cn(
                    'rounded-md px-1.5 py-px font-inter text-[11px] font-medium text-warn-strong',
                    insideTail
                      ? 'bg-card ring-1 ring-inset ring-warn/40'
                      : 'bg-warn-muted',
                  )}
                >
                  Most self time
                </span>
              ) : null}
            </span>
          ) : null}
        </div>
      </div>
    </div>
  )
})

interface DisplayState {
  expandedIds: Set<string>
}

type DisplayAction =
  | { type: 'TOGGLE_SPAN'; spanId: string }
  | { type: 'SET_ALL_EXPANDED'; ids: Set<string> }

function displayReducer(
  state: DisplayState,
  action: DisplayAction,
): DisplayState {
  switch (action.type) {
    case 'TOGGLE_SPAN': {
      const next = new Set(state.expandedIds)
      if (next.has(action.spanId)) next.delete(action.spanId)
      else next.add(action.spanId)
      return { expandedIds: next }
    }
    case 'SET_ALL_EXPANDED':
      return { expandedIds: action.ids }
  }
}

interface HoverState {
  id: string
  x: number
  y: number
}

interface ToolbarProps {
  toolbarStart?: ReactNode
  expandAll: () => void
  collapseAll: () => void
  showExpandControls: boolean
  spanGroups: readonly SpanGroup[]
  workerGroups: readonly SpanGroup[]
  internalGroups: readonly SpanGroup[]
  spanFilter?: SpanFilterControls
  hiddenSpanCount: number
  visibleCount: number
  totalCount: number
}

function Toolbar({
  toolbarStart,
  expandAll,
  collapseAll,
  showExpandControls,
  spanGroups,
  workerGroups,
  internalGroups,
  spanFilter,
  hiddenSpanCount,
  visibleCount,
  totalCount,
}: ToolbarProps) {
  const filterable =
    spanFilter &&
    (spanGroups.length > 0 ||
      workerGroups.length > 0 ||
      internalGroups.length > 0 ||
      hiddenSpanCount > 0)
  return (
    <div className="flex h-9 shrink-0 items-center gap-2 border-b border-border px-3">
      {toolbarStart}
      {showExpandControls ? (
        <div className="flex items-center gap-0.5">
          <Tooltip>
            <TooltipTrigger
              render={
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  onClick={expandAll}
                  aria-label="expand all spans"
                />
              }
            >
              <ChevronsDown className="size-4" aria-hidden />
            </TooltipTrigger>
            <TooltipContent side="bottom">Expand all</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger
              render={
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  onClick={collapseAll}
                  aria-label="collapse all spans"
                />
              }
            >
              <ChevronsUp className="size-4" aria-hidden />
            </TooltipTrigger>
            <TooltipContent side="bottom">Collapse all</TooltipContent>
          </Tooltip>
        </div>
      ) : null}
      <span className="ml-auto flex items-center gap-2">
        {filterable && spanFilter ? (
          <SpanFilterMenu
            groups={spanGroups}
            workerGroups={workerGroups}
            internalGroups={internalGroups}
            hiddenKeys={spanFilter.hiddenGroups}
            hiddenWorkerKeys={spanFilter.hiddenWorkers}
            shownInternalKeys={spanFilter.shownInternal}
            hiddenSpanCount={hiddenSpanCount}
            onToggle={spanFilter.toggleGroup}
            onToggleWorker={spanFilter.toggleWorker}
            onToggleInternal={spanFilter.toggleInternal}
            onClear={() => spanFilter.clear(internalGroups.map((g) => g.key))}
          />
        ) : null}
        <span className="text-[11px] text-muted-foreground tabular-nums">
          {formatSpanCount(totalCount, visibleCount)}
        </span>
      </span>
    </div>
  )
}

export function WaterfallChart({
  data,
  onSpanClick,
  selectedSpanId,
  spanGroupKey,
  spanFilter,
  showExpandControls = true,
  toolbarStart,
  fitContent = false,
}: WaterfallChartProps) {
  const reduceMotion = useReducedMotion() === true
  const [{ expandedIds }, dispatch] = useReducer(displayReducer, {
    expandedIds: new Set<string>(),
  })
  const containerRef = useRef<HTMLDivElement | null>(null)

  // The hidden-group/worker selection lives with the caller so the
  // waterfall and the timeline share one selection; this component only
  // derives the menu's entries and applies the selection.
  const filterEnabled = !!spanGroupKey && !!spanFilter
  const spansById = useMemo(
    () => new Map(data.spans.map((s) => [s.span_id, s])),
    [data.spans],
  )
  const spanGroups = useMemo(
    () =>
      filterEnabled && spanGroupKey
        ? deriveSpanGroups(data.spans, (s) =>
            internalFamilyOf(s.attributes) ? null : spanGroupKey(s, spansById),
          )
        : [],
    [data.spans, spanGroupKey, spansById, filterEnabled],
  )
  const workerGroups = useMemo(
    () =>
      filterEnabled
        ? deriveSpanGroups(data.spans, (s) =>
            internalFamilyOf(s.attributes) ? null : workerGroupKey(s),
          )
        : [],
    [data.spans, filterEnabled],
  )
  const internalGroups = useMemo(
    () =>
      filterEnabled
        ? deriveSpanGroups(data.spans, (s) => internalFamilyOf(s.attributes))
        : [],
    [data.spans, filterEnabled],
  )
  const visibleData = useMemo(
    () =>
      filterEnabled
        ? applyHiddenSpanFilters(data, spanGroupKey, spanFilter)
        : data,
    [data, spanGroupKey, spanFilter, filterEnabled],
  )

  // The span column's width: dragged on the axis divider, remembered.
  const [spanColWidth, setSpanColWidth] = useState<number>(() => {
    if (typeof window === 'undefined') return DEFAULT_SPAN_COL_WIDTH
    const saved = window.localStorage.getItem(SPAN_COL_WIDTH_KEY)
    const parsed = saved ? Number.parseInt(saved, 10) : Number.NaN
    return Number.isFinite(parsed)
      ? Math.min(MAX_SPAN_COL_WIDTH, Math.max(MIN_SPAN_COL_WIDTH, parsed))
      : DEFAULT_SPAN_COL_WIDTH
  })
  const colResizeRef = useRef<{ startX: number; startWidth: number } | null>(
    null,
  )
  const spanColWidthRef = useRef(spanColWidth)
  spanColWidthRef.current = spanColWidth
  useEffect(() => {
    window.localStorage.setItem(SPAN_COL_WIDTH_KEY, String(spanColWidth))
  }, [spanColWidth])
  useEffect(() => {
    let raf: number | null = null
    const onMove = (e: MouseEvent) => {
      if (!colResizeRef.current || raf !== null) return
      raf = requestAnimationFrame(() => {
        raf = null
        const drag = colResizeRef.current
        if (!drag) return
        setSpanColWidth(
          Math.min(
            MAX_SPAN_COL_WIDTH,
            Math.max(
              MIN_SPAN_COL_WIDTH,
              drag.startWidth + e.clientX - drag.startX,
            ),
          ),
        )
      })
    }
    const onUp = () => {
      if (!colResizeRef.current) return
      colResizeRef.current = null
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
    }
    window.addEventListener('mousemove', onMove)
    window.addEventListener('mouseup', onUp)
    return () => {
      window.removeEventListener('mousemove', onMove)
      window.removeEventListener('mouseup', onUp)
      if (raf !== null) cancelAnimationFrame(raf)
    }
  }, [])
  const startColResize = (e: React.MouseEvent) => {
    e.preventDefault()
    colResizeRef.current = {
      startX: e.clientX,
      startWidth: spanColWidthRef.current,
    }
    document.body.style.cursor = 'col-resize'
    document.body.style.userSelect = 'none'
  }

  // The card's width and the bar track's, measured: the span column gives
  // way on a narrow card, the ruler thins its labels and each duration
  // label is placed in pixels against the track.
  const rootRef = useRef<HTMLDivElement | null>(null)
  const trackRef = useRef<HTMLDivElement | null>(null)
  const [widths, setWidths] = useState({ root: 0, track: 0 })
  useEffect(() => {
    const root = rootRef.current
    const track = trackRef.current
    if (!root || !track) return
    const sync = () =>
      setWidths((prev) => {
        const next = { root: root.clientWidth, track: track.clientWidth }
        return prev.root === next.root && prev.track === next.track
          ? prev
          : next
      })
    sync()
    const observer = new ResizeObserver(sync)
    observer.observe(root)
    observer.observe(track)
    return () => observer.disconnect()
  }, [])
  const effectiveColWidth =
    widths.root > 0
      ? Math.min(
          spanColWidth,
          Math.max(
            SPAN_COL_FLOOR,
            Math.round(widths.root * SPAN_COL_MAX_SHARE),
          ),
        )
      : spanColWidth

  const totalMs = data.total_duration_ms || 1
  const ticks = useMemo(() => {
    const all = GRID_TICKS.map((pct) => ({
      pct,
      label: pct === 0 ? '0' : formatDuration((totalMs * pct) / 100),
    }))
    if (widths.track <= 0) return all
    const labelPx =
      Math.max(...all.map((t) => t.label.length)) * TICK_CHAR_PX + 4
    // middle labels are centred on their tick, the end ones hang inward:
    // a step must hold one and a half labels
    const keep = new Set(
      rulerLabelFractions(widths.track, labelPx * 1.5 + 8).map((f) =>
        Math.round(f * 100),
      ),
    )
    return all.filter((t) => keep.has(t.pct))
  }, [totalMs, widths.track])

  const spanTree = useMemo(
    () => buildSpanTree(visibleData.spans),
    [visibleData.spans],
  )
  // Keyed on the RAW spans so only a trace switch re-expands everything.
  useEffect(() => {
    dispatch({
      type: 'SET_ALL_EXPANDED',
      ids: new Set(data.spans.map((s) => s.span_id)),
    })
  }, [data.spans])

  const visibleSpans = useMemo(
    () =>
      flattenTree(spanTree, {
        expandedIds,
        hideEngineRouting: true,
        collapseEngineRoutingPairs: false,
      }),
    [spanTree, expandedIds],
  )
  // "Most self time" = children's time taken out (the header's stat of the
  // same name). By total duration the root always wins; the slowest LEAF
  // tagged a 1 ms publish under a 4 s handler. Only rows on screen compete:
  // engine routing spans never get one, and a winner folded inside a
  // collapsed parent wore an invisible tag.
  const slowestId = useMemo(() => {
    const shown = new Set(visibleSpans.map((r) => r.span_id))
    return (
      slowestBySelfTime(visibleData.spans, totalMs, (s) => shown.has(s.span_id))
        ?.spanId ?? null
    )
  }, [visibleData.spans, visibleSpans, totalMs])
  const live = useMemo(() => data.spans.some((s) => s.pending), [data.spans])

  const virtualizer = useVirtualizer({
    count: visibleSpans.length,
    getScrollElement: () => containerRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 16,
  })
  const virtualRows = virtualizer.getVirtualItems()
  const contentHeight = virtualizer.getTotalSize()

  const toggleExpand = useCallback((spanId: string) => {
    dispatch({ type: 'TOGGLE_SPAN', spanId })
  }, [])

  // The hover card: plain state on the chart, stable callbacks on the
  // memo'd rows, so a mouse sweep re-renders the card and nothing else.
  // A click holds the card down until the pointer really moves: the span
  // panel opening beside the chart re-lays the rows out under a still
  // pointer, and a card raised there covered the row just opened.
  const [hover, setHover] = useState<HoverState | null>(null)
  const hoverHoldRef = useRef<{ x: number; y: number } | null>(null)
  const handleHoverMove = useCallback(
    (span: VisualizationSpan, e: React.PointerEvent) => {
      if (colResizeRef.current || e.pointerType === 'touch') return
      const hold = hoverHoldRef.current
      if (hold) {
        if (
          Math.max(
            Math.abs(e.clientX - hold.x),
            Math.abs(e.clientY - hold.y),
          ) <= 4
        )
          return
        hoverHoldRef.current = null
      }
      setHover({ id: span.span_id, x: e.clientX, y: e.clientY })
    },
    [],
  )
  const handleSpanClick = useCallback(
    (span: VisualizationSpan) => {
      setHover((prev) => {
        if (prev) hoverHoldRef.current = { x: prev.x, y: prev.y }
        return null
      })
      onSpanClick(span)
    },
    [onSpanClick],
  )
  const handleHoverEnd = useCallback((spanId: string) => {
    setHover((prev) => (prev?.id === spanId ? null : prev))
  }, [])
  const hoveredCard = useMemo(() => {
    if (!hover) return null
    const span = visibleSpans.find((s) => s.span_id === hover.id)
    if (!span) return null
    const start = (span.start_percent / 100) * totalMs
    const cardSpan: TimelineSpan = {
      id: span.span_id,
      startTime: start,
      endTime: start + span.duration_ms,
      status: span.pending && span.status !== 'error' ? 'pending' : span.status,
      label: formatSpanLabel(span),
      meta: getWorkerName(span),
    }
    return { cardSpan, tracePercent: Math.min(100, span.width_percent) }
  }, [hover, visibleSpans, totalMs])

  const columnStyle = {
    '--span-col-width': `${effectiveColWidth}px`,
  } as React.CSSProperties

  return (
    <div
      ref={rootRef}
      className={cn('flex flex-col font-inter', !fitContent && 'h-full')}
      style={columnStyle}
    >
      <Toolbar
        toolbarStart={toolbarStart}
        expandAll={() =>
          dispatch({
            type: 'SET_ALL_EXPANDED',
            ids: new Set(data.spans.map((s) => s.span_id)),
          })
        }
        collapseAll={() =>
          dispatch({ type: 'SET_ALL_EXPANDED', ids: new Set() })
        }
        showExpandControls={showExpandControls}
        spanGroups={spanGroups}
        workerGroups={workerGroups}
        internalGroups={internalGroups}
        spanFilter={spanFilter}
        hiddenSpanCount={data.spans.length - visibleData.spans.length}
        visibleCount={visibleSpans.length}
        totalCount={data.span_count}
      />

      {/* The axis: "Span" over the tree, the ticks over the bars. */}
      <div className="grid h-7 shrink-0 grid-cols-[var(--span-col-width)_1fr] items-center border-b border-border font-mono text-[11px] text-muted-foreground">
        <div className="relative flex h-full items-center pl-3">
          <span className="font-inter font-medium">Span</span>
          {/* biome-ignore lint/a11y/useSemanticElements: <hr> cannot host a drag handle */}
          <div
            // biome-ignore lint/a11y/useAriaPropsForRole: a resizable column divider, no keyboard contract
            role="separator"
            aria-label="resize span column"
            aria-orientation="vertical"
            tabIndex={0}
            onMouseDown={startColResize}
            onDoubleClick={() => setSpanColWidth(DEFAULT_SPAN_COL_WIDTH)}
            title="drag to resize, double-click to reset"
            className="group absolute top-0 -right-1 bottom-0 z-10 w-2 cursor-col-resize"
          >
            <span className="absolute top-0 bottom-0 left-[3px] w-px bg-border transition-colors group-hover:bg-muted-foreground" />
          </div>
        </div>
        <div className="h-full pr-4">
          <div ref={trackRef} className="relative h-full">
            {ticks.map(({ pct, label }) => (
              <span
                key={pct}
                className={cn(
                  'absolute top-1/2 -translate-y-1/2 tabular-nums',
                  pct === 100
                    ? '-translate-x-full'
                    : pct > 0 && '-translate-x-1/2',
                )}
                style={{ left: `${pct}%` }}
              >
                {label}
              </span>
            ))}
          </div>
        </div>
      </div>

      {/* biome-ignore lint/a11y/noStaticElementInteractions: mouse-leave only dismisses the pointer-driven hover card */}
      <div
        ref={containerRef}
        className={cn(
          'relative min-h-0 overflow-y-auto',
          fitContent ? 'max-h-[60dvh]' : 'flex-1',
        )}
        style={fitContent ? { height: contentHeight } : undefined}
        onMouseLeave={() => setHover(null)}
      >
        <div style={{ height: contentHeight }} className="relative">
          {/* Gridlines run the full height behind the rows, one per tick,
              and the playhead on a live trace. */}
          <div
            aria-hidden
            className="pointer-events-none absolute inset-y-0 right-4"
            style={{ left: effectiveColWidth }}
          >
            {GRID_TICKS.map((pct) => (
              <span
                key={pct}
                className="absolute inset-y-0 w-px bg-border"
                style={{ left: `${pct}%` }}
              />
            ))}
            {live ? (
              <span className="absolute inset-y-0 right-0 w-px bg-ok">
                <span className="absolute -top-0 -left-[3px] size-[7px] rounded-full bg-ok live-dot" />
              </span>
            ) : null}
          </div>

          {virtualRows.map((vrow) => {
            const span = visibleSpans[vrow.index]
            if (!span) return null
            return (
              <div
                key={vrow.key}
                data-index={vrow.index}
                className="absolute top-0 left-0 w-full"
                style={{
                  height: ROW_HEIGHT,
                  transform: `translateY(${vrow.start}px)`,
                }}
              >
                <WaterfallRow
                  span={span}
                  index={vrow.index}
                  isSelected={selectedSpanId === span.span_id}
                  isExpanded={expandedIds.has(span.span_id)}
                  isSlowest={slowestId === span.span_id}
                  trackPx={widths.track}
                  compact={effectiveColWidth < COMPACT_SPAN_COL_PX}
                  reduceMotion={reduceMotion}
                  onSpanClick={handleSpanClick}
                  onToggleExpand={toggleExpand}
                  onHoverMove={handleHoverMove}
                  onHoverEnd={handleHoverEnd}
                />
              </div>
            )
          })}
        </div>
      </div>

      {hover && hoveredCard ? (
        <SpanHoverCard
          span={hoveredCard.cardSpan}
          now={totalMs}
          x={hover.x}
          y={hover.y}
          relativeStart
          tracePercent={hoveredCard.tracePercent}
        />
      ) : null}
    </div>
  )
}
