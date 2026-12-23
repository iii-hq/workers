/**
 * Width state + drag handling for the span detail panel — the single
 * resizable split left in TracesV2 now that the trace detail fills the
 * canvas (the old 3-panel list/trace/span maths lived in
 * `useResizablePanels`, deleted with the list split).
 *
 * Below `SPAN_PANEL_COVER_BELOW` the panel no longer sits beside the
 * trace: it `covers` the container at its full width. Side by side, a
 * 520 px pane left the trace 240 px and a phone about 90 — headings cut to
 * "sho…", ruler labels piled up. The width is measured on the CONTAINER
 * (a ResizeObserver), not the window: the page can sit in a narrow pane on
 * a wide screen.
 */

import { useCallback, useEffect, useRef, useState } from 'react'

const SPAN_PANEL_DEFAULT = 400
export const SPAN_PANEL_MIN = 280
/** room always kept for the trace detail next to the panel */
const NEIGHBOR_MIN_WIDTH = 360
/** the resize handle the page draws between the trace and the panel */
const SEPARATOR_WIDTH = 3
/** narrower than this, the panel and a readable trace can't share a row */
export const SPAN_PANEL_COVER_BELOW =
  SPAN_PANEL_MIN + NEIGHBOR_MIN_WIDTH + SEPARATOR_WIDTH
const FALLBACK_CONTAINER_WIDTH = 1200

export interface UseSpanPanelResizeReturn {
  width: number
  min: number
  max: number
  /** the container is too narrow to share: the panel takes all of it */
  covers: boolean
  isResizing: boolean
  startResize: (e: React.MouseEvent) => void
  reset: () => void
}

/** The panel's width for a container width and the width the user chose. */
export function spanPanelLayout(
  containerWidth: number,
  chosenWidth: number,
): { width: number; max: number; covers: boolean } {
  const max = Math.max(SPAN_PANEL_MIN, containerWidth - NEIGHBOR_MIN_WIDTH)
  if (containerWidth < SPAN_PANEL_COVER_BELOW) {
    // the page drops the separator while the panel covers, so the panel
    // takes the whole row — 3px short left a sliver of the list showing
    const width = Math.max(containerWidth, 0)
    return { width, max: width, covers: true }
  }
  return {
    width: Math.max(SPAN_PANEL_MIN, Math.min(chosenWidth, max)),
    max,
    covers: false,
  }
}

export function useSpanPanelResize(
  containerRef: React.RefObject<HTMLDivElement | null>,
): UseSpanPanelResizeReturn {
  const [chosen, setChosen] = useState(SPAN_PANEL_DEFAULT)
  const [containerWidth, setContainerWidth] = useState(FALLBACK_CONTAINER_WIDTH)
  const [isResizing, setIsResizing] = useState(false)
  const dragRef = useRef<{ x: number; width: number } | null>(null)

  const { width, max, covers } = spanPanelLayout(containerWidth, chosen)
  const maxRef = useRef(max)
  maxRef.current = max

  const startResize = useCallback(
    (e: React.MouseEvent) => {
      // a covering panel has nothing to share the row with
      if (covers) return
      e.preventDefault()
      dragRef.current = { x: e.clientX, width }
      setIsResizing(true)
      document.body.style.cursor = 'col-resize'
      document.body.style.userSelect = 'none'
    },
    [width, covers],
  )

  useEffect(() => {
    const onMouseMove = (e: MouseEvent) => {
      const drag = dragRef.current
      if (!drag) return
      const next = drag.width + (drag.x - e.clientX)
      setChosen(Math.max(SPAN_PANEL_MIN, Math.min(maxRef.current, next)))
    }
    const onMouseUp = () => {
      if (!dragRef.current) return
      dragRef.current = null
      setIsResizing(false)
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
    }
    document.addEventListener('mousemove', onMouseMove)
    document.addEventListener('mouseup', onMouseUp)
    return () => {
      document.removeEventListener('mousemove', onMouseMove)
      document.removeEventListener('mouseup', onMouseUp)
    }
  }, [])

  // Track the container itself (pane splits resize it without a window
  // resize). The container can mount after this hook's first render, so
  // every commit checks whether the observed element is still the one.
  const observedRef = useRef<{ el: Element; ro: ResizeObserver } | null>(null)
  useEffect(() => {
    const el = containerRef.current
    if (observedRef.current?.el === el) return
    observedRef.current?.ro.disconnect()
    observedRef.current = null
    if (!el || typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(() => setContainerWidth(el.clientWidth))
    ro.observe(el)
    observedRef.current = { el, ro }
    setContainerWidth(el.clientWidth)
  })
  useEffect(() => () => observedRef.current?.ro.disconnect(), [])

  const reset = useCallback(() => setChosen(SPAN_PANEL_DEFAULT), [])

  return {
    width,
    min: covers ? width : SPAN_PANEL_MIN,
    max,
    covers,
    isResizing,
    startResize,
    reset,
  }
}
