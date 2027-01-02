/**
 * The TracesV2 masthead: the live Timeline wearing the page-header chrome.
 * Replaces the old `$ traces` + h1 header block — the strip IS the title
 * row now. One 3px line per SPAN across all traces, arranged
 * HIERARCHICALLY like the detail view's `TraceTimeline` and sliding
 * through a 60s window; hovering a bar shows the span's details, clicking
 * it opens its owning trace.
 *
 * Bars come straight from the all-spans feed (`useAllSpans`: a compact
 * trace-first seed, re-run on every trace activity tick): a pending span
 * renders as a LIVE bar growing along the now-edge and settles when a later
 * seed brings its close, so liveness is span-accurate — no trace-level
 * correction needed.
 * Engine routing wrappers are skipped (see `storedSpansToTimelineSpans`).
 *
 * The visualization: every parent sits on a line above the spans it
 * triggered (elbow connectors tie them together, child bars are inset
 * from their parent's left edge), sequential subtrees share a line
 * flame-graph style and only genuinely concurrent subtrees stack further
 * down. Lines carry no icons or in-bar labels — the SpanHoverCard does the
 * talking. There is no lane cap: lines stack as tall as they need and the
 * viewport scrolls vertically when they outgrow the strip. No selection
 * ring either — the strip doesn't mark the open trace (hover keeps a 1px
 * ink ring so the pointer can find the 3px target).
 *
 * Motion: the sliding window rides a virtual clock (parks when idle,
 * whooshes on catch-up, re-bases on long jumps); one rAF loop slides the
 * ruler and lines tracks in lockstep and grows live bars along the
 * now-edge (the right edge rides `viewNow`; the hierarchy keeps the LEFT
 * edge fixed, so growth is width-only).
 *
 * Which bars are VISIBLE is the same hidden span-group / worker selection
 * the detail views use (`lib/spanFilters.ts`, one shared `spanFilter`
 * instance per page) — the funnel menu in the header row lists the strip's
 * current function families and workers, and hiding one here hides it in
 * the waterfall too. On an all-spans strip that menu is the volume control:
 * hide the bookkeeping families and the strip reads as real work.
 *
 * Chrome sits in a header row above the visualization (solid `bg-bg`,
 * bounded by 1px rules): the eyebrow + paused badge on the left, the
 * follow-turn toggle and span-filter funnel on the right. The follow
 * toggle (shown when the page wires `onToggleFollowTurns`) auto-opens the
 * trace of the active chat's live turn — user interactions only, never
 * sub-agents (see `hooks/useFollowLiveTurn.ts`).
 *
 * Hierarchy edges come from `TimelineSpan.parentId` (nearest non-routing
 * ancestor, resolved by `storedSpansToTimelineSpans`). A span whose
 * parent isn't in the pruned window renders as a root. Root placement is
 * STICKY: a root subtree keeps the line it had while that line is free.
 * Re-packing from scratch moved every later trace up a line whenever an
 * early one was pruned off the left edge — measured live as one bar in
 * nine hopping lines every half second.
 * In practice that's calm — a subtree placed below a live one keeps
 * time-overlapping it after it settles (the child started while the
 * parent ran), so settling rarely reshuffles lines; arrivals of
 * concurrent children grow their subtree downward exactly like the
 * detail view would.
 */

import { Crosshair, Pause } from '@iii-workers/icons'
import {
  type CSSProperties,
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { StoredSpan } from '../../api/traces'
import { useIsOutOfSight } from '../../host'
import type { SpanFilterControls } from '../../lib/spanFilters'
import { storedSpansToTimelineSpans } from '../../lib/timelineSpans'
import { formatDuration } from '../../lib/traceUtils'
import { Toggle } from '../../ui/shadcn/toggle'
import { cn } from '../../ui/utils'
import { LiveBadge } from '../LiveBadge'
import { computeTicks, effectiveEnd, type TimelineSpan } from './layout'
import { RulerLabels } from './RulerLabels'
import { SpanFilterMenu } from './SpanFilterMenu'
import { SpanHoverCard } from './SpanHoverCard'
import {
  coveredSpanGroups,
  deriveSpanGroups,
  isSpanBarHidden,
  reparentThroughHidden,
} from './spanVisibility'
import { resolveColor } from './spanVisuals'

export interface TimelineStripProps {
  /** every span the strip may show (`useAllSpans` seed + live stream) */
  spans: readonly StoredSpan[]
  /** the first read hasn't answered yet: say so instead of an empty grid */
  loading?: boolean
  /** when the engine last reported activity (`Date.now()`); the view keeps
   *  following the clock while it does, even if reads lag behind */
  lastActivityRef?: { readonly current: number }
  isPaused: boolean
  /** clicking a bar opens its owning trace's detail */
  onTraceClick?: (traceId: string) => void
  /** the page's shared span-filter selection (`useSpanFilterSelection`);
   *  the funnel menu is hidden when omitted and every bar shows */
  spanFilter?: SpanFilterControls
  /** auto-open the active chat's live turn trace (persisted per browser) */
  followTurns?: boolean
  /** toggle handler; the follow button is hidden when omitted */
  onToggleFollowTurns?: () => void
  /** visible window, ms (default 60s) */
  windowMs?: number
  className?: string
}

const PRUNE_SLACK_MS = 15_000
/** cadence of the prune re-evaluation while any bar is live: each tick
 *  re-lays out the whole strip, and the prune keeps `PRUNE_SLACK_MS` */
const LIVENESS_TICK_MS = 5_000
/** Frames without movement before the loop sleeps: more than one, for browsers
 *  whose clock only moves in coarse steps. */
const STILL_FRAMES = 30

/* ------------------------------------------------------------------ */
/* hierarchical layout (TraceTimeline's model on the live span feed)    */
/* ------------------------------------------------------------------ */

/** the line geometry: 5px bars on an 11px rhythm, tall enough to read as
    bars rather than dots and to take a 1px hover ring without filling in */
const BAR_HEIGHT = 5
const ROW_PITCH = 11
const CONTENT_PAD_Y = 4
/** minimum left inset of a child bar from its parent's — the hierarchy padding */
const DEPTH_INDENT = 12
/** breathing room between sequential bars sharing a line */
const SIBLING_GAP = 3
/** the connector rail drops from just inside the parent bar's left edge */
const RAIL_INSET = 3
/** no icon square to preserve — just enough pixels to hover */
const MIN_BAR_WIDTH = 8

const EDGE_FADE_PX = 48
/** how far past the last span's end the view parks when everything is done */
const FREEZE_MARGIN_MS = 1_500
/** Keep following the wall clock this long after the last span ended:
 *  longer than the gap between two seeds on a busy engine. */
const FOLLOW_IDLE_MS = 10_000
/** exponential catch-up time constant — a 30s gap whooshes in well under 1s */
const CATCH_UP_TAU_MS = 100
/** A root subtree at least this long (or nested, or running) packs before
 *  lone short spans; see `packSubtrees`. */
const SIGNIFICANT_MS = 500
/** Stand-in for hosts that don't report engine activity. */
const NO_ACTIVITY = { current: 0 }

export interface PlacedSpan {
  span: TimelineSpan
  /** vertical line index (0 = top) */
  line: number
  /** index into the placed array; emission is pre-order so parent < child */
  parentIndex: number | null
}

interface HierarchyLayout {
  placed: PlacedSpan[]
  lineCount: number
  /** each root subtree's line, fed back as the next layout's preference */
  rootLines: Map<string, number>
}

/** A subtree's footprint: the lines it spans and its full time extent. */
interface SubtreeInfo {
  height: number
  minStart: number
  maxEnd: number
  /** line offset relative to the parent's line, assigned while packing */
  offset: number
}

function rowTop(line: number): number {
  return CONTENT_PAD_Y + line * ROW_PITCH
}

/** The pixel floors a bar is drawn with, as durations at the current
 *  scale: a bar spans at least `minMs`, sits `indentMs` right of its
 *  parent, and keeps `gapMs` clear of the next bar on its line. */
interface DrawFloors {
  minMs: number
  indentMs: number
  gapMs: number
}

function drawFloors(pxPerMs: number): DrawFloors {
  if (!(pxPerMs > 0)) return { minMs: 0, indentMs: 0, gapMs: 0 }
  return {
    minMs: MIN_BAR_WIDTH / pxPerMs,
    indentMs: DEPTH_INDENT / pxPerMs,
    gapMs: SIBLING_GAP / pxPerMs,
  }
}

/** open end = still running: occupies its lines until it settles; a
 *  settled bar occupies what it is DRAWN over, minimum width and gap
 *  included */
function occupancyEnd(
  span: TimelineSpan,
  drawStart: number,
  floors: DrawFloors,
): number {
  if (span.endTime == null) return Number.POSITIVE_INFINITY
  return Math.max(span.endTime, drawStart + floors.minMs) + floors.gapMs
}

/**
 * Greedy first-fit packing of sibling subtrees, flame-graph style — the
 * same rule as `TraceTimeline.tsx`: each subtree is a solid rectangle
 * (time extent × line span); siblings are placed in start order at the
 * smallest offset ≥ `firstOffset` where they collide with no earlier
 * sibling, so sequential subtrees share lines and only concurrent ones
 * stack. Mutates each child's `info.offset`; returns lines consumed.
 */
function packSubtrees(
  children: readonly TimelineSpan[],
  info: ReadonlyMap<string, SubtreeInfo>,
  firstOffset: number,
  preferred?: ReadonlyMap<string, number>,
): number {
  const placed: SubtreeInfo[] = []
  let deepest = firstOffset
  const collides = (rect: SubtreeInfo, offset: number) =>
    placed.find(
      (other) =>
        rect.minStart < other.maxEnd &&
        other.minStart < rect.maxEnd &&
        offset < other.offset + other.height &&
        other.offset < offset + rect.height,
    )
  const place = (child: TimelineSpan, wanted?: number) => {
    const rect = info.get(child.id)
    if (!rect) return
    let offset = firstOffset
    if (
      wanted !== undefined &&
      wanted >= firstOffset &&
      !collides(rect, wanted)
    ) {
      offset = wanted
    } else {
      for (
        let hit = collides(rect, offset);
        hit;
        hit = collides(rect, offset)
      ) {
        offset = hit.offset + hit.height
      }
    }
    rect.offset = offset
    placed.push(rect)
    deepest = Math.max(deepest, offset + rect.height)
  }
  if (!preferred || preferred.size === 0) {
    for (const child of children) place(child)
    return deepest
  }
  // Subtrees that already had a line keep it while it is free, and are
  // placed first so a late arrival that STARTED earlier (a long trace
  // listed when it closes) can't push them around; newcomers then fill
  // the gaps first-fit. Among newcomers, significant subtrees (nested,
  // long or running) go before lone short spans, so a long trace arriving
  // with a batch of 1ms dashes isn't packed under all of them. Placed bars
  // are never displaced: moving them made bars hop rows and vanish.
  // Real duration, not the drawn extent: at strip scale a 1ms dash is drawn
  // (and occupies) hundreds of milliseconds.
  const significant = (child: TimelineSpan) =>
    (info.get(child.id)?.height ?? 1) > 1 ||
    child.endTime == null ||
    child.endTime - child.startTime >= SIGNIFICANT_MS
  for (const child of children) {
    const wanted = preferred.get(child.id)
    if (wanted !== undefined) place(child, wanted)
  }
  for (const pass of [true, false]) {
    for (const child of children) {
      if (preferred.has(child.id) || significant(child) !== pass) continue
      place(child)
    }
  }
  return deepest
}

/**
 * Resolve the live span set into positioned lines — `TraceTimeline`'s
 * two-pass layout (iterative post-order footprints, then pre-order line
 * emission with parents before children) with two live-feed adaptations:
 * roots are spans whose `parentId` is absent from the CURRENT window, and
 * a still-running span's extent is open-ended so nothing packs onto its
 * lines until it settles. Spans stranded by malformed parent chains are
 * appended on their own lines at the bottom.
 *
 * Lines are packed by what each bar is DRAWN over at `pxPerMs`, not by its
 * bare time extent. At 60s per strip a millisecond span is a fraction of a
 * pixel yet draws 8px wide, 12px right of its parent: packed by time alone,
 * a trace every 120ms shared one line and each bar shoved the next right —
 * ten times faster than time moves — so busy lines ran off the now-edge
 * (and, once capped there, piled up on it). Packed by drawn extent, a bar
 * that would collide takes another line instead.
 */
export function buildHierarchyLayout(
  spans: readonly TimelineSpan[],
  pxPerMs = 0,
  previousRootLines?: ReadonlyMap<string, number>,
): HierarchyLayout {
  const floors = drawFloors(pxPerMs)
  const byId = new Map(spans.map((s) => [s.id, s]))
  const childrenOf = new Map<string, TimelineSpan[]>()
  const roots: TimelineSpan[] = []
  for (const s of spans) {
    if (s.parentId && byId.has(s.parentId) && s.parentId !== s.id) {
      const siblings = childrenOf.get(s.parentId)
      if (siblings) siblings.push(s)
      else childrenOf.set(s.parentId, [s])
    } else {
      roots.push(s)
    }
  }

  const byStart = (a: TimelineSpan, b: TimelineSpan) =>
    a.startTime - b.startTime || (a.id < b.id ? -1 : 1)
  roots.sort(byStart)
  for (const list of childrenOf.values()) list.sort(byStart)

  // Pre-order: where each bar is drawn from — its start, but never closer
  // than the indent to its parent's drawn start.
  const drawStart = new Map<string, number>()
  {
    const stack: TimelineSpan[] = [...roots]
    for (const r of roots) drawStart.set(r.id, r.startTime)
    while (stack.length > 0) {
      const node = stack.pop() as TimelineSpan
      const from = drawStart.get(node.id) as number
      for (const kid of childrenOf.get(node.id) ?? []) {
        if (drawStart.has(kid.id)) continue
        drawStart.set(kid.id, Math.max(kid.startTime, from + floors.indentMs))
        stack.push(kid)
      }
    }
  }
  const startOf = (span: TimelineSpan) =>
    drawStart.get(span.id) ?? span.startTime

  // Post-order: subtree footprints. `seen` is marked on push so a
  // malformed cycle can never re-enter the stack.
  const info = new Map<string, SubtreeInfo>()
  const seen = new Set<string>()
  const postStack: Array<{ node: TimelineSpan; expanded: boolean }> = []
  for (let i = roots.length - 1; i >= 0; i--) {
    seen.add(roots[i].id)
    postStack.push({ node: roots[i], expanded: false })
  }
  while (postStack.length > 0) {
    const frame = postStack[postStack.length - 1]
    const kids = childrenOf.get(frame.node.id)
    if (!frame.expanded) {
      frame.expanded = true
      if (kids) {
        for (let i = kids.length - 1; i >= 0; i--) {
          if (seen.has(kids[i].id)) continue
          seen.add(kids[i].id)
          postStack.push({ node: kids[i], expanded: false })
        }
      }
      continue
    }
    postStack.pop()
    const span = frame.node
    let minStart = startOf(span)
    let maxEnd = occupancyEnd(span, minStart, floors)
    if (kids) {
      for (const kid of kids) {
        const ki = info.get(kid.id)
        if (!ki) continue
        if (ki.minStart < minStart) minStart = ki.minStart
        if (ki.maxEnd > maxEnd) maxEnd = ki.maxEnd
      }
    }
    const height = kids ? Math.max(1, packSubtrees(kids, info, 1)) : 1
    info.set(span.id, { height, minStart, maxEnd, offset: 0 })
  }

  let lineCount = packSubtrees(roots, info, 0, previousRootLines)
  const rootLines = new Map<string, number>()
  for (const r of roots) {
    const ri = info.get(r.id)
    if (ri) rootLines.set(r.id, ri.offset)
  }

  // Pre-order: absolute lines, parents emitted before their children.
  const placed: PlacedSpan[] = []
  const preStack: Array<{
    node: TimelineSpan
    line: number
    parentIndex: number | null
  }> = []
  for (let i = roots.length - 1; i >= 0; i--) {
    const ri = info.get(roots[i].id)
    if (!ri) continue
    preStack.push({ node: roots[i], line: ri.offset, parentIndex: null })
  }
  while (preStack.length > 0) {
    const frame = preStack.pop() as (typeof preStack)[number]
    const index = placed.length
    placed.push({
      span: frame.node,
      line: frame.line,
      parentIndex: frame.parentIndex,
    })
    const kids = childrenOf.get(frame.node.id)
    if (!kids) continue
    for (let i = kids.length - 1; i >= 0; i--) {
      const ki = info.get(kids[i].id)
      if (!ki) continue
      preStack.push({
        node: kids[i],
        line: frame.line + ki.offset,
        parentIndex: index,
      })
    }
  }

  if (placed.length < spans.length) {
    const emitted = new Set(placed.map((p) => p.span.id))
    for (const s of spans) {
      if (emitted.has(s.id)) continue
      placed.push({ span: s, line: lineCount++, parentIndex: null })
    }
  }
  return { placed, lineCount, rootLines }
}

/* ------------------------------------------------------------------ */
/* the live hierarchical visualization                                  */
/* ------------------------------------------------------------------ */

interface TimelineProps {
  spans: readonly TimelineSpan[]
  /** stand still (the page is paused) */
  held?: boolean
  lastActivityRef?: { readonly current: number }
  /** said in the middle of an empty strip (loading, all filtered out) */
  emptyLabel?: string
  /** the view started standing still (its time) or moves again (`null`) */
  onHoldChange?: (heldAt: number | null) => void
  /** visible window, ms (default 60s) */
  windowMs?: number
  /** tick line cadence, ms (default 15s) */
  tickMs?: number
  onSpanClick?: (span: TimelineSpan) => void
  className?: string
}

export interface BarRect {
  left: number
  width: number
  /** starts after the view's now: not drawn until the clock reaches it */
  ahead: boolean
}

interface LiveBarEntry {
  el: HTMLElement
  /** track-coordinate left edge — fixed by the hierarchy; only width grows */
  left: number
}

/**
 * Bar geometry in emission order, track coordinates (`timeBase` = x 0).
 *
 * A bar sits at its start time, nudged right only to read as hierarchy:
 * never closer than DEPTH_INDENT to its parent's left edge, and clear of
 * the previous bar on its line by SIBLING_GAP. Those nudges are pixel
 * floors on a 60s window, where a millisecond span is a fraction of a
 * pixel, so a burst of short nested or sequential spans would cascade far
 * past its real end. Every bar is therefore capped at the now-edge
 * (`edge - MIN_BAR_WIDTH`): a burst that runs out of room piles up against
 * the edge instead of running off-screen, and unrolls as the window
 * slides and the edge moves on.
 *
 * The geometry is a function of each bar's own lineage and line — a later
 * burst never moves an earlier trace — so the strip stays still while
 * spans arrive; only capped bars move, and only rightward, toward the
 * place their nudges ask for. Live bars ride the edge.
 *
 * Nothing is drawn past the edge: a bar's right end is clamped to it, and
 * a span that starts after `now` is marked `ahead` and left out until the
 * clock reaches it. While the view is held (hover, focus, pause) or
 * behind a slow engine, `now` stands still while newer spans arrive;
 * drawn, they piled up on the edge, stretched from the cap to their real
 * end, then snapped to size once the view caught up.
 */
export function placeBars(
  placed: readonly PlacedSpan[],
  timeBase: number,
  pxPerMs: number,
  now: number,
): BarRect[] {
  const out: BarRect[] = []
  const lineRight = new Map<number, number>()
  const edge = (now - timeBase) * pxPerMs
  const cap = edge - MIN_BAR_WIDTH
  for (const p of placed) {
    let left = (p.span.startTime - timeBase) * pxPerMs
    if (p.parentIndex != null) {
      left = Math.max(left, out[p.parentIndex].left + DEPTH_INDENT)
    }
    const prevRight = lineRight.get(p.line)
    if (prevRight != null) left = Math.max(left, prevRight + SIBLING_GAP)
    if (pxPerMs > 0) left = Math.min(left, cap)
    let right = (effectiveEnd(p.span, now) - timeBase) * pxPerMs
    if (pxPerMs > 0) right = Math.min(right, edge)
    const width = Math.max(right - left, MIN_BAR_WIDTH)
    out.push({ left, width, ahead: p.span.startTime > now })
    lineRight.set(p.line, Math.max(prevRight ?? left, left + width))
  }
  return out
}

/** Lines and pixels kept rendered beyond the viewport while culling. */
const OVERSCAN_LINES = 6
const OVERSCAN_PX = 160

interface StripBarProps {
  id: string
  ariaLabel: string
  top: number
  left: number
  width: number
  color: string
  live: boolean
  hovered: boolean
  enter: boolean
  clickable: boolean
  /** the strip's one tab stop (roving tabindex — see `onBarKeyDown`) */
  tabStop: boolean
  onEnter: (id: string) => void
  onLeave: (id: string) => void
  onFocusBar: (id: string, el: HTMLElement) => void
  onBlurBar: (id: string) => void
  onClick: (id: string) => void
  registerLive: (id: string, left: number, el: HTMLElement | null) => void
}

/** One line, memoised so a hover or a structural tick re-renders only the
 *  bars whose props changed. The fill is the worker hue mixed toward the
 *  page by `--strip-bar-mix` (full strength on dark, softened on light,
 *  where the saturated ramp at this size reads as confetti). A re-pack
 *  glides the bar to its new line instead of teleporting it; width is left
 *  alone so a live bar's per-frame growth stays crisp. */
const StripBar = memo(function StripBar({
  id,
  ariaLabel,
  top,
  left,
  width,
  color,
  live,
  hovered,
  enter,
  clickable,
  tabStop,
  onEnter,
  onLeave,
  onFocusBar,
  onBlurBar,
  onClick,
  registerLive,
}: StripBarProps) {
  return (
    <button
      type="button"
      ref={live ? (el) => registerLive(id, left, el) : undefined}
      aria-label={ariaLabel}
      data-span-id={id}
      tabIndex={tabStop ? 0 : -1}
      // Pointer, not mouse: a touch tap fires a mouseenter with no leave,
      // which held the strip until the next tap elsewhere.
      onPointerEnter={(e) => {
        if (e.pointerType !== 'touch') onEnter(id)
      }}
      onPointerLeave={() => onLeave(id)}
      onFocus={(e) => onFocusBar(id, e.currentTarget)}
      onBlur={() => onBlurBar(id)}
      onClick={clickable ? () => onClick(id) : undefined}
      className={cn(
        'absolute rounded-[2.5px] transition-[top,left] duration-[var(--motion-duration-panel)] ease-[var(--motion-ease-standard)]',
        enter && 'timeline-enter',
        live && 'trace-running-quiet',
        'focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring',
        clickable ? 'cursor-pointer' : 'cursor-default',
      )}
      style={{
        top,
        height: BAR_HEIGHT,
        left,
        width,
        backgroundColor: `color-mix(in oklab, ${color} var(--strip-bar-mix, 100%), var(--color-bg))`,
        boxShadow: hovered ? '0 0 0 1px var(--color-ink)' : undefined,
        zIndex: hovered ? 5 : undefined,
      }}
    />
  )
})

/** The hover card at the pointer; owns the pointer position itself so the
 *  strip's React state only changes when the hovered bar changes. */
function StripHoverCard({
  span,
  now,
  viewportRef,
  anchorRef,
  followPointer,
}: {
  span: TimelineSpan
  now: number
  viewportRef: React.RefObject<HTMLDivElement | null>
  /** where the card opens: the pointer, or below the focused bar */
  anchorRef: React.RefObject<{ x: number; y: number }>
  /** track the pointer while it moves (hover); a focused bar's card stays */
  followPointer: boolean
}) {
  const [pos, setPos] = useState(() => anchorRef.current)
  useEffect(() => {
    const el = viewportRef.current
    if (!el || !followPointer) return
    const onMove = (e: PointerEvent) => setPos({ x: e.clientX, y: e.clientY })
    el.addEventListener('pointermove', onMove, { passive: true })
    return () => el.removeEventListener('pointermove', onMove)
  }, [viewportRef, followPointer])
  return <SpanHoverCard span={span} now={now} x={pos.x} y={pos.y} />
}

function spanAriaLabel(span: TimelineSpan, now: number): string {
  const duration = formatDuration(effectiveEnd(span, now) - span.startTime)
  const state = span.endTime == null ? ' · running' : ''
  return `${span.label ?? span.id} · ${duration}${state}`
}

/**
 * Where the virtual clock wants to be: the wall clock while anything is
 * running or anything ended within `FOLLOW_IDLE_MS`, just past the latest
 * end once the engine has gone quiet, and parked in place when there are
 * no spans at all.
 *
 * Parking the moment everything settled made a busy engine whose workers
 * only report closed spans lurch: between two seeds every span was
 * settled, so the view parked at the newest end, then jumped forward when
 * the next seed brought newer ones — every 2–3s. A slow engine (reads
 * taking 7–8s) did the same on a longer beat, so activity the engine
 * reported within `FOLLOW_IDLE_MS` keeps the view following too: the
 * activity feed is fast even when reads are not. Exported for tests.
 */
export function desiredViewNow(
  spans: readonly TimelineSpan[],
  wallNow: number,
  current: number,
  lastActivityAt = 0,
): number {
  let latestEnd = Number.NEGATIVE_INFINITY
  for (const s of spans) {
    if (s.endTime == null) return wallNow
    if (s.endTime > latestEnd) latestEnd = s.endTime
  }
  if (latestEnd === Number.NEGATIVE_INFINITY) return current
  if (latestEnd >= wallNow - FOLLOW_IDLE_MS) return wallNow
  if (lastActivityAt >= wallNow - FOLLOW_IDLE_MS) return wallNow
  return Math.min(wallNow, latestEnd + FREEZE_MARGIN_MS)
}

function Timeline({
  spans,
  held = false,
  lastActivityRef,
  emptyLabel,
  onHoldChange,
  windowMs = 60_000,
  tickMs = 15_000,
  onSpanClick,
  className,
}: TimelineProps) {
  const viewportRef = useRef<HTMLDivElement>(null)
  const trackRef = useRef<HTMLDivElement>(null)
  const rulerTrackRef = useRef<HTMLDivElement>(null)
  const liveBarsRef = useRef(new Map<string, LiveBarEntry>())
  const [width, setWidth] = useState(0)
  // Origin of the track's time-pixel coordinate space. Re-based when the
  // virtual clock makes a long jump so pixel offsets never grow huge.
  const [timeBase, setTimeBase] = useState(() => Date.now())
  const [structureNow, setStructureNow] = useState(timeBase)
  // What the pointer rests on, and which bar has keyboard focus: kept apart
  // so leaving a focused bar with the mouse doesn't drop its card, and a
  // blur doesn't drop the card of the bar under the pointer.
  const [pointerId, setPointerId] = useState<string | null>(null)
  const [focusedId, setFocusedId] = useState<string | null>(null)
  const holdRef = useRef(false)
  const pointerRef = useRef({ x: 0, y: 0 })
  /** Where the keyboard-focused bar's card anchors (below the bar). */
  const focusPointRef = useRef({ x: 0, y: 0 })
  const [scrollTop, setScrollTop] = useState(0)
  const scrollFrameRef = useRef(0)
  const onScroll = useCallback(() => {
    if (scrollFrameRef.current) return
    scrollFrameRef.current = requestAnimationFrame(() => {
      scrollFrameRef.current = 0
      const el = viewportRef.current
      if (!el) return
      setScrollTop((prev) =>
        Math.abs(prev - el.scrollTop) < (OVERSCAN_LINES * ROW_PITCH) / 2
          ? prev
          : el.scrollTop,
      )
    })
  }, [])
  useEffect(() => () => cancelAnimationFrame(scrollFrameRef.current), [])
  const [viewportHeight, setViewportHeight] = useState(0)

  const pxPerMs = width > 0 ? width / windowMs : 0

  // The virtual clock, advanced by the rAF loop.
  const clockRef = useRef({ viewNow: timeBase, lastWall: 0 })

  // Snapshot render-derived values for the rAF loop (which has no deps).
  const motionRef = useRef({ width: 0, pxPerMs: 0, timeBase, windowMs })
  motionRef.current = { width, pxPerMs, timeBase, windowMs }
  const spansRef = useRef<readonly TimelineSpan[]>(spans)
  spansRef.current = spans
  const lastActivity = lastActivityRef ?? NO_ACTIVITY

  // Line placement is a pure function of the span set (open ends pack as
  // unbounded), so it only recomputes when the feed changes — never on the
  // 4Hz structural tick.
  const rootLinesRef = useRef<ReadonlyMap<string, number>>(new Map())
  const layout = useMemo(() => {
    const next = buildHierarchyLayout(spans, pxPerMs, rootLinesRef.current)
    rootLinesRef.current = next.rootLines
    return next
  }, [spans, pxPerMs])

  // Bar geometry in track coordinates (see `placeBars`). Live widths
  // refresh at 4Hz here and per-frame in `applyMotion`.
  const rects = useMemo(
    () => placeBars(layout.placed, timeBase, pxPerMs, structureNow),
    [layout, pxPerMs, timeBase, structureNow],
  )

  // Elbow connectors: one rail dropping from each parent's left edge down
  // to its lowest child line, and one horizontal stub reaching the FIRST
  // child on each line — later bars on a shared line read as the
  // sequential continuation of that elbow.
  const connectors = useMemo(() => {
    const lowestChildLine = new Map<number, number>()
    const stubs: Array<{
      id: string
      left: number
      top: number
      width: number
    }> = []
    const stubbedLines = new Set<string>()
    layout.placed.forEach((p, i) => {
      if (p.parentIndex == null) return
      const current = lowestChildLine.get(p.parentIndex)
      if (current == null || p.line > current) {
        lowestChildLine.set(p.parentIndex, p.line)
      }
      const lineKey = `${p.parentIndex}:${p.line}`
      if (stubbedLines.has(lineKey)) return
      stubbedLines.add(lineKey)
      const from = rects[p.parentIndex].left + RAIL_INSET
      stubs.push({
        id: p.span.id,
        left: from,
        top: rowTop(p.line) + BAR_HEIGHT / 2,
        width: Math.max(rects[i].left - from, 0),
      })
    })
    const rails = [...lowestChildLine].map(([parent, lowest]) => {
      const top = rowTop(layout.placed[parent].line) + BAR_HEIGHT
      return {
        id: layout.placed[parent].span.id,
        left: rects[parent].left + RAIL_INSET,
        top,
        height: rowTop(lowest) + BAR_HEIGHT / 2 - top,
      }
    })
    return { rails, stubs }
  }, [layout, rects])

  const ticks = useMemo(
    () => computeTicks(structureNow, windowMs, tickMs),
    [structureNow, windowMs, tickMs],
  )

  const contentHeight = layout.lineCount * ROW_PITCH + CONTENT_PAD_Y * 2

  const isOutOfSight = useIsOutOfSight()

  /**
   * Advance the virtual clock, position the tracks, and grow live bars.
   * Runs per animation frame; React state is only touched on long jumps
   * (re-base) — never on the steady path. Growth is WIDTH-only: the
   * hierarchy owns the left edge, the right edge rides `viewNow`.
   * Returns whether the clock moved: parked, or out of sight, there is
   * nothing to animate.
   */
  const applyMotion = useCallback((): boolean => {
    const m = motionRef.current
    const track = trackRef.current
    if (!track || m.width <= 0 || isOutOfSight()) return false

    const wallNow = Date.now()
    const clock = clockRef.current
    const dt =
      clock.lastWall === 0
        ? 16
        : Math.min(1_000, Math.max(0, wallNow - clock.lastWall))
    clock.lastWall = wallNow
    const before = clock.viewNow

    // Hovering a bar holds the view still, so the bar (and its card) stay
    // under the pointer while it is read; leaving catches up in one glide.
    // Pausing holds it too: what you paused on stays put.
    const desired = holdRef.current
      ? clock.viewNow
      : desiredViewNow(
          spansRef.current,
          wallNow,
          clock.viewNow,
          lastActivity.current,
        )
    const gap = desired - clock.viewNow
    if (Math.abs(gap) > m.windowMs) {
      // Far target (past history seeding in, or a huge idle gap): jump and
      // re-base the coordinate origin instead of whooshing across it.
      clock.viewNow = desired
      setTimeBase(desired)
      setStructureNow(Math.round(desired))
    } else if (gap > 0) {
      // Frame-rate-independent exponential ease toward the target.
      const k = 1 - Math.exp(-dt / CATCH_UP_TAU_MS)
      const next = clock.viewNow + gap * k
      clock.viewNow = desired - next < 1 ? desired : next
    }
    // gap in [-windowMs, 0]: parked — the view never drifts backward.

    const viewNow = clock.viewNow
    const shift = `translate3d(${m.width - (viewNow - m.timeBase) * m.pxPerMs}px, 0, 0)`
    track.style.transform = shift
    const ruler = rulerTrackRef.current
    if (ruler) ruler.style.transform = shift
    const nowEdge = (viewNow - m.timeBase) * m.pxPerMs
    for (const { el, left } of liveBarsRef.current.values()) {
      el.style.width = `${Math.max(nowEdge - left, MIN_BAR_WIDTH)}px`
    }
    if (viewNow !== before) return true
    // The time it stood still is no step to catch up in one frame: the next
    // move starts as a glide. (Behind but not moved: called twice in one
    // millisecond.)
    if (gap <= 0) clock.lastWall = 0
    return false
  }, [lastActivity, isOutOfSight])

  // Measure the viewport (px-per-ms scale) before first paint.
  useLayoutEffect(() => {
    const el = viewportRef.current
    if (!el) return
    const observer = new ResizeObserver((entries) => {
      setWidth(entries[0].contentRect.width)
      setViewportHeight(entries[0].contentRect.height)
    })
    observer.observe(el)
    setWidth(el.clientWidth)
    setViewportHeight(el.clientHeight)
    return () => observer.disconnect()
  }, [])

  // Re-position after every commit so newly mounted bars never flash at x=0.
  const wakeRef = useRef<(() => void) | null>(null)
  useLayoutEffect(() => {
    if (applyMotion()) wakeRef.current?.()
  })

  // The loop runs while the view moves and sleeps while it is parked. New
  // spans (the commit above) and the structural tick below wake it. Falls back
  // to a 2Hz step under reduced motion.
  useEffect(() => {
    const reduced = window.matchMedia(
      '(prefers-reduced-motion: reduce)',
    ).matches
    if (reduced) {
      const interval = setInterval(applyMotion, 500)
      return () => clearInterval(interval)
    }
    let raf = 0
    let still = 0
    const loop = () => {
      still = applyMotion() ? 0 : still + 1
      if (still < STILL_FRAMES) {
        raf = requestAnimationFrame(loop)
        return
      }
      raf = 0
    }
    const wake = () => {
      still = 0
      if (raf === 0) raf = requestAnimationFrame(loop)
    }
    wake()
    wakeRef.current = wake
    return () => {
      wakeRef.current = null
      cancelAnimationFrame(raf)
    }
  }, [applyMotion])

  // Coarse structural tick: prune, extend ticks, refresh live widths. Reads
  // the virtual clock, so structure freezes with the track when parked
  // (identical state values bail out of re-rendering).
  useEffect(() => {
    const tick = () => {
      // Timers go on in a hidden tab and behind another page, where nobody
      // sees the strip. Each tick would render it, and that moves the clock
      // for the next one.
      if (isOutOfSight()) return
      if (applyMotion()) wakeRef.current?.()
      setStructureNow(Math.round(clockRef.current.viewNow))
    }
    const interval = setInterval(tick, 250)
    // Seen again: right at once, not at the next tick.
    document.addEventListener('visibilitychange', tick)
    return () => {
      clearInterval(interval)
      document.removeEventListener('visibilitychange', tick)
    }
  }, [applyMotion, isOutOfSight])

  const registerLiveBar = useCallback(
    (id: string, left: number, el: HTMLElement | null) => {
      if (el) liveBarsRef.current.set(id, { el, left })
      else liveBarsRef.current.delete(id)
    },
    [],
  )

  const hoverEnter = useCallback((id: string) => setPointerId(id), [])
  // Keyboard: the strip is ONE tab stop (the last bar focused, else the
  // newest bar on screen); arrows move between bars. A focused bar shows
  // its card and holds the view, exactly like hovering it.
  const [focusId, setFocusId] = useState<string | null>(null)
  const focusBar = useCallback((id: string, el: HTMLElement) => {
    const r = el.getBoundingClientRect()
    focusPointRef.current = { x: r.left + r.width / 2, y: r.bottom }
    setFocusId(id)
    setFocusedId(id)
  }, [])
  const blurBar = useCallback(
    (id: string) => setFocusedId((f) => (f === id ? null : f)),
    [],
  )
  const onBarKeyDown = useCallback((e: React.KeyboardEvent) => {
    const cur = (e.target as HTMLElement).closest<HTMLElement>(
      'button[data-span-id]',
    )
    const viewport = viewportRef.current
    if (!cur || !viewport) return
    const view = viewport.getBoundingClientRect()
    const bars = [
      ...viewport.querySelectorAll<HTMLElement>('button[data-span-id]'),
    ]
      .map((el) => ({ el, r: el.getBoundingClientRect() }))
      .filter(({ r }) => r.right > view.left && r.left < view.right)
    const c = cur.getBoundingClientRect()
    const sameLine = bars
      .filter(({ r }) => Math.abs(r.top - c.top) < 1)
      .sort((a, b) => a.r.left - b.r.left)
    const at = sameLine.findIndex(({ el }) => el === cur)
    const nearestOn = (pick: (top: number) => boolean, far: boolean) => {
      const lines = bars.filter(({ r }) => pick(r.top))
      if (lines.length === 0) return undefined
      const target = lines.reduce((best, b) =>
        far
          ? b.r.top < best.r.top
            ? b
            : best
          : b.r.top > best.r.top
            ? b
            : best,
      ).r.top
      return lines
        .filter(({ r }) => Math.abs(r.top - target) < 1)
        .sort(
          (a, b) => Math.abs(a.r.left - c.left) - Math.abs(b.r.left - c.left),
        )[0]
    }
    let next: { el: HTMLElement } | undefined
    if (e.key === 'ArrowLeft') next = sameLine[at - 1]
    else if (e.key === 'ArrowRight') next = sameLine[at + 1]
    else if (e.key === 'Home') next = sameLine[0]
    else if (e.key === 'End') next = sameLine[sameLine.length - 1]
    else if (e.key === 'ArrowUp') next = nearestOn((t) => t < c.top - 1, false)
    else if (e.key === 'ArrowDown') next = nearestOn((t) => t > c.top + 1, true)
    else return
    e.preventDefault()
    if (!next) return
    next.el.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    next.el.focus()
  }, [])
  const hoverLeave = useCallback(
    (id: string) => setPointerId((h) => (h === id ? null : h)),
    [],
  )
  const onSpanClickRef = useRef(onSpanClick)
  onSpanClickRef.current = onSpanClick
  const spanById = useMemo(() => new Map(spans.map((s) => [s.id, s])), [spans])
  const clickSpan = useCallback(
    (id: string) => {
      const span = spanById.get(id)
      if (!span || !onSpanClickRef.current) return
      // The trace opens below: drop the card so it doesn't sit over the
      // detail, and let the view catch up.
      setPointerId(null)
      setFocusedId(null)
      onSpanClickRef.current(span)
    },
    [spanById],
  )

  // Culling: the track slides under a fixed viewport, so a bar is on
  // screen when its track-space x plus the current shift lands inside the
  // strip's width. The shift is read off the structural clock (250ms
  // cadence) with overscan to cover the per-frame drift between ticks,
  // and lines outside the vertical scroll window are skipped too.
  const visible = useMemo(() => {
    const out: number[] = []
    if (width <= 0) return out
    const shift = width - (structureNow - timeBase) * pxPerMs
    const xMin = -shift - OVERSCAN_PX
    const xMax = width - shift + OVERSCAN_PX
    const topLine =
      Math.floor((scrollTop - CONTENT_PAD_Y) / ROW_PITCH) - OVERSCAN_LINES
    const bottomLine =
      Math.ceil(
        (scrollTop + Math.max(viewportHeight, 1) - CONTENT_PAD_Y) / ROW_PITCH,
      ) + OVERSCAN_LINES
    for (let i = 0; i < layout.placed.length; i++) {
      const p = layout.placed[i]
      const r = rects[i]
      const live = p.span.endTime == null
      if (
        !r.ahead &&
        p.line >= topLine &&
        p.line <= bottomLine &&
        r.left <= xMax &&
        (live || r.left + r.width >= xMin)
      ) {
        out.push(i)
      }
    }
    return out
  }, [
    layout,
    rects,
    width,
    structureNow,
    timeBase,
    pxPerMs,
    scrollTop,
    viewportHeight,
  ])
  const enteredRef = useRef(new Set<string>())

  // The roving tab stop: the last focused bar while it is rendered, else
  // the newest rendered bar.
  const tabStopId = useMemo(() => {
    let newest: string | null = null
    let newestRight = Number.NEGATIVE_INFINITY
    for (const i of visible) {
      const id = layout.placed[i].span.id
      if (id === focusId) return id
      const right = rects[i].left + rects[i].width
      if (right > newestRight) {
        newestRight = right
        newest = id
      }
    }
    return newest
  }, [visible, layout, rects, focusId])

  // A bar that left the screen (pruned, culled) fires no leave or blur:
  // only a rendered bar holds the view or shows a card, so a vanished one
  // can't freeze the strip.
  const renderedIds = useMemo(
    () => new Set(visible.map((i) => layout.placed[i].span.id)),
    [visible, layout],
  )
  const pointerShown = pointerId != null && renderedIds.has(pointerId)
  const focusShown = focusedId != null && renderedIds.has(focusedId)
  const holding = held || pointerShown || focusShown
  holdRef.current = holding
  const onHoldChangeRef = useRef(onHoldChange)
  onHoldChangeRef.current = onHoldChange
  useEffect(() => {
    onHoldChangeRef.current?.(holding ? clockRef.current.viewNow : null)
  }, [holding])
  // The card: the bar under the pointer, else the focused bar. If the span
  // was pruned the card disappears; if its status or end changed, the
  // card shows it.
  const cardId = pointerShown ? pointerId : focusShown ? focusedId : null
  const hoveredSpan = cardId ? (spanById.get(cardId) ?? null) : null

  // Bars inside the time window but on lines below the viewport: a burst
  // stacks dozens of lines and the strip shows a handful, so say how many
  // are out of sight instead of hiding them silently.
  const belowCount = useMemo(() => {
    if (width <= 0 || viewportHeight <= 0) return 0
    const shift = width - (structureNow - timeBase) * pxPerMs
    const bottom = scrollTop + viewportHeight
    let n = 0
    for (let i = 0; i < layout.placed.length; i++) {
      const r = rects[i]
      if (r.ahead) continue
      const x0 = r.left + shift
      if (x0 + r.width < 0 || x0 > width) continue
      if (rowTop(layout.placed[i].line) + BAR_HEIGHT > bottom) n++
    }
    return n
  }, [
    layout,
    rects,
    width,
    viewportHeight,
    structureNow,
    timeBase,
    pxPerMs,
    scrollTop,
  ])

  const x = (t: number) => (t - timeBase) * pxPerMs
  // A tick label shows only while it fits left of the now-edge: a label
  // cut in half at the edge ("02:5") reads as noise.
  const nowX = x(structureNow)

  const maskStyle: CSSProperties = {
    maskImage: `linear-gradient(to right, transparent 0px, black ${EDGE_FADE_PX}px)`,
    WebkitMaskImage: `linear-gradient(to right, transparent 0px, black ${EDGE_FADE_PX}px)`,
  }

  return (
    <div className={cn('relative flex h-full w-full flex-col', className)}>
      {/* time ruler: an in-flow row on top of the lines — the timestamps
          slide with the track but never overlap the bars */}
      <div className="relative h-5 shrink-0 overflow-hidden" style={maskStyle}>
        {width > 0 && (
          <div
            ref={rulerTrackRef}
            className="absolute inset-0 will-change-transform"
          >
            <RulerLabels
              ticks={ticks}
              timeBase={timeBase}
              pxPerMs={pxPerMs}
              nowX={nowX}
            />
          </div>
        )}
      </div>

      {/* the lines viewport: slides horizontally with the track, scrolls
          vertically when the hierarchy outgrows the strip */}
      <div
        ref={viewportRef}
        className="relative min-h-0 flex-1 overflow-y-auto overflow-x-hidden"
        style={maskStyle}
        onScroll={onScroll}
        onPointerMove={(e) => {
          pointerRef.current = { x: e.clientX, y: e.clientY }
        }}
      >
        {width > 0 && (
          // biome-ignore lint/a11y/noStaticElementInteractions: arrow keys bubble up from the focused bar button
          <div
            ref={trackRef}
            onKeyDown={onBarKeyDown}
            className="relative will-change-transform"
            style={{ height: contentHeight, minHeight: '100%' }}
          >
            {/* tick lines every 15s, riding the track */}
            {ticks.map((t) => (
              <div
                key={t}
                className="absolute inset-y-0 w-px bg-border"
                style={{ left: x(t) }}
              />
            ))}

            {/* parent → child elbow connectors */}
            {connectors.rails.map((rail) => (
              <div
                key={rail.id}
                aria-hidden
                className="absolute w-px bg-ink/15"
                style={{
                  left: rail.left,
                  top: rail.top,
                  height: rail.height,
                }}
              />
            ))}
            {connectors.stubs.map((stub) => (
              <div
                key={stub.id}
                aria-hidden
                className="absolute h-px bg-ink/15"
                style={{
                  left: stub.left,
                  top: stub.top,
                  width: stub.width,
                }}
              />
            ))}

            {/* the 3px lines: parents above what they triggered — only
                the ones inside the strip's window */}
            {visible.map((i) => {
              const p = layout.placed[i]
              const span = p.span
              const rect = rects[i]
              const enter = !enteredRef.current.has(span.id)
              if (enter) enteredRef.current.add(span.id)
              return (
                <StripBar
                  key={span.id}
                  id={span.id}
                  ariaLabel={spanAriaLabel(span, structureNow)}
                  top={rowTop(p.line)}
                  left={rect.left}
                  width={rect.width}
                  color={resolveColor(span)}
                  live={span.endTime == null}
                  hovered={cardId === span.id}
                  enter={enter}
                  clickable={!!onSpanClick}
                  tabStop={span.id === tabStopId}
                  onEnter={hoverEnter}
                  onLeave={hoverLeave}
                  onFocusBar={focusBar}
                  onBlurBar={blurBar}
                  onClick={clickSpan}
                  registerLive={registerLiveBar}
                />
              )
            })}
          </div>
        )}
      </div>

      {emptyLabel && spans.length === 0 && (
        <div
          role="status"
          className="pointer-events-none absolute inset-x-0 top-5 bottom-0 flex items-center justify-center text-[13px] text-muted-foreground"
        >
          {emptyLabel}
        </div>
      )}

      {belowCount > 0 && (
        <button
          type="button"
          onClick={() =>
            viewportRef.current?.scrollBy({
              top: Math.max(viewportHeight - ROW_PITCH, ROW_PITCH),
              behavior: 'smooth',
            })
          }
          className="absolute left-2 bottom-1.5 z-10 h-5 rounded-full border border-border bg-background/90 px-2 text-[12px] text-muted-foreground tabular-nums hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
        >
          {belowCount.toLocaleString()} more below
        </button>
      )}

      {hoveredSpan && (
        // Keyed by bar and source: each bar's card opens at its own anchor
        // instead of inheriting the previous card's position.
        <StripHoverCard
          key={`${pointerShown ? 'pointer' : 'focus'}:${hoveredSpan.id}`}
          span={hoveredSpan}
          now={structureNow}
          viewportRef={viewportRef}
          anchorRef={pointerShown ? pointerRef : focusPointRef}
          followPointer={pointerShown}
        />
      )}
    </div>
  )
}

/* ------------------------------------------------------------------ */
/* the strip: header chrome around the hierarchical visualization       */
/* ------------------------------------------------------------------ */

export function TimelineStrip({
  spans: storedSpans,
  loading = false,
  lastActivityRef,
  isPaused,
  onTraceClick,
  spanFilter,
  followTurns,
  onToggleFollowTurns,
  windowMs = 60_000,
  className,
}: TimelineStripProps) {
  // Prune-window evaluation instant. Only re-ticked while something is live —
  // an idle strip renders exactly as often as its data changes.
  const [now, setNow] = useState(() => Date.now())
  // While the view stands still (hover, focus, pause) spans keep arriving;
  // pruning off the newest of them would empty the held view from the left.
  const [heldAt, setHeldAt] = useState<number | null>(null)

  // Converted once per feed change, not on every liveness tick.
  const converted = useMemo(
    () => storedSpansToTimelineSpans(storedSpans),
    [storedSpans],
  )
  const allSpans = useMemo(() => {
    const all = converted
    // Keep one window behind the NEWEST effective end so layout stays cheap
    // as history accumulates. The cutoff keys off the data, not the wall
    // clock: when the engine is idle the view parks at the last span's end,
    // and a wall-clock cutoff would filter that history out from under the
    // frozen view. Live spans count as `now`.
    let newestEnd = Number.NEGATIVE_INFINITY
    for (const s of all) {
      const end = s.endTime ?? Math.max(now, s.startTime)
      if (end > newestEnd) newestEnd = end
    }
    if (newestEnd === Number.NEGATIVE_INFINITY) return all
    const anchor = heldAt == null ? newestEnd : Math.min(newestEnd, heldAt)
    const cutoff = anchor - windowMs - PRUNE_SLACK_MS
    return all.filter((s) => (s.endTime ?? newestEnd) >= cutoff)
  }, [converted, now, windowMs, heldAt])

  // The funnel menu lists the strip's CURRENT function families / workers
  // (hidden entries included, so they can be un-hidden), sharing the hidden
  // sets with the detail views. Internal bars (`iii.tag.hidden` call-site
  // tag) get their own menu section instead of counting toward the normal
  // spans/workers entries.
  const groups = useMemo(
    () =>
      deriveSpanGroups(allSpans, (s: TimelineSpan) =>
        s.internalKey ? null : s.groupKey,
      ),
    [allSpans],
  )
  const workerGroups = useMemo(
    () =>
      deriveSpanGroups(allSpans, (s: TimelineSpan) =>
        s.internalKey ? null : s.workerKey,
      ),
    [allSpans],
  )
  // Span groups every one of whose spans sits on a hidden worker: the menu
  // shows them unticked, since that worker is what hides them.
  const coveredGroups = useMemo(
    () => coveredSpanGroups(allSpans, spanFilter?.hiddenWorkers),
    [allSpans, spanFilter?.hiddenWorkers],
  )
  const internalGroups = useMemo(
    () => deriveSpanGroups(allSpans, (s: TimelineSpan) => s.internalKey),
    [allSpans],
  )

  // Hiding removes only the matched bars; their children re-attach to the
  // nearest kept ancestor so the hierarchy stays connected.
  const spans = useMemo(() => {
    if (!spanFilter) return allSpans
    return reparentThroughHidden(
      allSpans,
      (s: TimelineSpan) => !isSpanBarHidden(s, spanFilter),
    )
  }, [allSpans, spanFilter])

  // While any bar is live, tick the evaluation clock so the prune window
  // keeps advancing with the now-edge; once everything settles the strip
  // stops ticking and the view parks.
  const anyLive = useMemo(() => spans.some((s) => s.endTime == null), [spans])
  const isOutOfSight = useIsOutOfSight()
  useEffect(() => {
    if (!anyLive) return
    const look = () => {
      if (!isOutOfSight()) setNow(Date.now())
    }
    const id = setInterval(look, LIVENESS_TICK_MS)
    document.addEventListener('visibilitychange', look)
    return () => {
      clearInterval(id)
      document.removeEventListener('visibilitychange', look)
    }
  }, [anyLive, isOutOfSight])

  return (
    <div
      className={cn(
        'flex h-36 flex-shrink-0 flex-col overflow-hidden border-b border-border font-inter',
        className,
      )}
    >
      <div className="flex h-8 shrink-0 items-center justify-between bg-background">
        <div className="flex items-center gap-2 px-3">
          <span className="text-[13px] font-semibold text-foreground">
            Activity
          </span>
          <LiveBadge
            live={!isPaused}
            restLabel="Paused"
            restIcon={Pause}
            restTone="warn"
          />
        </div>

        {(spanFilter || onToggleFollowTurns) && (
          <div className="flex items-center gap-0.5 px-1.5">
            {onToggleFollowTurns && (
              <Toggle
                pressed={!!followTurns}
                onPressedChange={() => onToggleFollowTurns()}
                size="sm"
                aria-label="Follow chat turns"
                title={
                  followTurns
                    ? 'Following chat turns. Each new turn opens its trace here.'
                    : 'Follow chat turns: open the trace of each new turn as you send it'
                }
                className="h-7 min-w-7 rounded-md px-1.5 text-muted-foreground aria-pressed:text-foreground"
              >
                <Crosshair className="size-4" />
              </Toggle>
            )}
            {spanFilter && (
              <SpanFilterMenu
                groups={groups}
                workerGroups={workerGroups}
                internalGroups={internalGroups}
                hiddenKeys={spanFilter.hiddenGroups}
                coveredKeys={coveredGroups}
                hiddenWorkerKeys={spanFilter.hiddenWorkers}
                shownInternalKeys={spanFilter.shownInternal}
                hiddenSpanCount={allSpans.length - spans.length}
                onToggle={spanFilter.toggleGroup}
                onToggleWorker={spanFilter.toggleWorker}
                onToggleInternal={spanFilter.toggleInternal}
                onClear={() =>
                  spanFilter.clear(internalGroups.map((g) => g.key))
                }
              />
            )}
          </div>
        )}
      </div>

      <Timeline
        className="min-h-0 flex-1"
        spans={spans}
        held={isPaused}
        lastActivityRef={lastActivityRef}
        onHoldChange={setHeldAt}
        emptyLabel={
          spans.length > 0
            ? undefined
            : loading
              ? 'Loading activity'
              : allSpans.length > 0
                ? 'Every span here is hidden by filters'
                : undefined
        }
        windowMs={windowMs}
        onSpanClick={
          onTraceClick
            ? (span) => onTraceClick(span.traceId ?? span.id)
            : undefined
        }
      />
    </div>
  )
}
