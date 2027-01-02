import {
  type Ref,
  type RefObject,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { knownEqual } from './kept-row'
import {
  TimelineMinimap,
  type TimelineMinimapHandle,
  type TimelineMinimapPlace,
} from './TimelineMinimap'
import { TimelineMinimapRowsContext } from './TimelineMinimapPreview'
import { tailDistanceFromBottom } from './tail-scroll'
import {
  isTimelineMinimapTurnVisible,
  resolveTimelineMinimapCurrentIndex,
  resolveTimelineMinimapHasPersistentGutter,
  resolveTimelineMinimapHitStrip,
  resolveTimelineMinimapVisibleRange,
  TIMELINE_MINIMAP_TARGET_OFFSET,
} from './timeline-minimap-geometry'
import { createTimelineMinimapItems } from './timeline-minimap-items'
import { type FlatTimelineRow, WINDOW_OVERSCAN_ROWS } from './transcript-window'
import { type TranscriptVirtualizer, viewportStart } from './use-jump-to-row'

/** To the next (1) or previous (-1) turn. */
export type StepToTurn = (delta: 1 | -1) => void

/**
 * Ties the line map to the list: which turns are in view comes from the
 * virtualizer's row places, since most rows are not in the DOM. It listens to
 * the scroller itself, so scrolling draws the map and never the list.
 */
export function TranscriptMinimap({
  stepRef,
  containerRef,
  contentRef,
  virtualizer,
  rows,
  onJump,
}: {
  /** The keys for the previous and the next turn. */
  stepRef?: Ref<StepToTurn>
  containerRef: RefObject<HTMLElement | null>
  contentRef: RefObject<HTMLElement | null>
  virtualizer: TranscriptVirtualizer
  rows: readonly FlatTimelineRow[]
  onJump: (rowIndex: number) => void
}) {
  // The same items while a reply is written, so a word does not draw the map.
  const [itemsOf] = useState(createTimelineMinimapItems)
  const items = itemsOf(rows)
  const mapRef = useRef<TimelineMinimapHandle>(null)
  useImperativeHandle(stepRef, () => (delta) => mapRef.current?.step(delta), [])
  const [stripMap] = useState(() => new Map<string, HTMLSpanElement>())
  const litStripsRef = useRef(new Set<HTMLSpanElement>())
  const [pane, setPane] = useState<HTMLElement | null>(null)
  const [place, setPlace] = useState<TimelineMinimapPlace | null>(null)

  const refresh = useCallback(() => {
    const container = containerRef.current
    const { range } = virtualizer
    if (!container || !range) return
    const scroll = viewportStart(virtualizer, container)
    const { measurementsCache } = virtualizer
    // From what is on screen now: the virtualizer's own range can lag behind.
    const visibleFrom = (inset: number) =>
      resolveTimelineMinimapVisibleRange({
        startBuffered: range.startIndex - WINDOW_OVERSCAN_ROWS,
        endBuffered: Math.min(
          range.endIndex + WINDOW_OVERSCAN_ROWS,
          measurementsCache.length - 1,
        ),
        scroll: scroll + inset,
        scrollLength: container.clientHeight - inset,
        rowAtIndex: (index) => measurementsCache[index],
      })

    const visible = visibleFrom(0)
    // Long chats share a strip between items; it is in view if any of them is.
    const lit = new Set<HTMLSpanElement>()
    for (const [index, item] of items.entries()) {
      const strip = stripMap.get(item.id)
      if (
        strip &&
        isTimelineMinimapTurnVisible(
          item.rowIndex,
          items[index + 1]?.rowIndex,
          visible.start,
          visible.end,
        )
      )
        lit.add(strip)
    }
    for (const strip of litStripsRef.current) {
      if (!lit.has(strip)) strip.dataset.inView = 'false'
    }
    for (const strip of lit) {
      if (strip.dataset.inView !== 'true') strip.dataset.inView = 'true'
    }
    litStripsRef.current = lit

    // Leave out rows ending within the offset a jump leaves above its target, or
    // Next turn keeps retargeting the same row. 1px absorbs device-pixel scroll rounding.
    const current = visibleFrom(TIMELINE_MINIMAP_TARGET_OFFSET + 1)
    mapRef.current?.setCurrentIndex(
      resolveTimelineMinimapCurrentIndex({
        visibleStart: current.start,
        visibleEnd: current.end,
        rowIndices: items.map((item) => item.rowIndex),
      }),
    )
    // The exact bottom, not where following resumes: Next can still scroll there.
    mapRef.current?.setAtEnd(tailDistanceFromBottom(container) <= 1)
  }, [containerRef, items, stripMap, virtualizer])

  // One refresh a frame, once the rows that scrolled in are committed.
  useEffect(() => {
    const container = containerRef.current
    const content = contentRef.current
    if (!container || !content) return
    let frame: number | null = null
    const schedule = () => {
      if (frame !== null) return
      frame = requestAnimationFrame(() => {
        frame = null
        refresh()
      })
    }
    schedule()
    container.addEventListener('scroll', schedule, { passive: true })
    const observer = new ResizeObserver(schedule)
    observer.observe(container)
    observer.observe(content)
    return () => {
      container.removeEventListener('scroll', schedule)
      observer.disconnect()
      if (frame !== null) cancelAnimationFrame(frame)
    }
  }, [containerRef, contentRef, refresh])

  // Measured on the pane, not the window: two chats can stand side by side.
  useLayoutEffect(() => {
    const container = containerRef.current
    const content = contentRef.current
    if (!container || !content) return
    const measure = () => {
      // A hidden pane keeps its map.
      if (container.clientHeight === 0) return
      const style = getComputedStyle(container)
      const gutter =
        content.getBoundingClientRect().left -
        container.getBoundingClientRect().left
      const strip = resolveTimelineMinimapHitStrip(gutter)
      const next: TimelineMinimapPlace = {
        paneHeight: container.clientHeight,
        insetLeft: Number.parseFloat(style.paddingLeft) || 0,
        insetTop: Number.parseFloat(style.paddingTop) || 0,
        hitStripLeft: strip.left,
        hitStripWidth: strip.width,
        hasPersistentGutter: resolveTimelineMinimapHasPersistentGutter(gutter),
      }
      setPlace((current) => (knownEqual(current, next) ? current : next))
    }
    setPane(container.parentElement)
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(container)
    observer.observe(content)
    return () => observer.disconnect()
  }, [containerRef, contentRef])

  if (!pane || !place) return null
  return (
    <TimelineMinimapRowsContext value={rows}>
      <TimelineMinimap
        ref={mapRef}
        pane={pane}
        place={place}
        items={items}
        stripMap={stripMap}
        onStripsChange={refresh}
        onSelect={(item) => onJump(item.rowIndex)}
      />
    </TimelineMinimapRowsContext>
  )
}
