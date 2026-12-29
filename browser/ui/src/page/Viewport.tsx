import * as ConsoleUi from '@iii-dev/console-ui'
import uiClasses from '@iii-dev/console-ui/ui-classes'
import { Keyboard, LoaderCircle } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { type BrowserClickOptions, type BrowserPickHint, elementLabel } from '../lib/browser'
import { cn } from '../lib/cn'
import type { Annotation } from './annotations'
import type { LiveStream } from '../lib/live-stream'
import { createHintScheduler, type HintScheduler } from './hint-scheduler'
import { streamPoint, useStreamInput } from './stream-input'
import { TypingField } from './TypingField'
import type { LiveFrame } from './useLiveFrames'

/** Annotate mode: the frame is frozen, clicks drop pins instead of reaching
    the page, and the pins render over the picture. */
export interface ViewportAnnotation {
  annotations: readonly Annotation[]
  selectedId: string | null
  onAdd: (x: number, y: number) => void
  onSelect: (id: string | null) => void
  onMove: (id: string, x: number, y: number) => void
  onRemove: (id: string) => void
  onNote: (id: string, note: string) => void
  tool?: 'pin' | 'rect' | 'arrow' | 'select'
  drawColor?: string
  onAddShape?: (kind: 'rect' | 'arrow', x: number, y: number) => void
  onResizeShape?: (x2: number, y2: number) => void
  onEndShape?: () => void
}

/**
 * The session viewport: the latest screencast frame scaled to fit the pane
 * (aspect preserved, centered, letterboxed), acting as a real browser
 * surface. Mouse and keyboard map from the rendered image rect to
 * page-viewport space, so the mapping survives any pane size: clicks, double
 * clicks, right clicks, wheel scroll, and (while the surface is focused)
 * typing and special keys all forward as `browser::act` (characters by way
 * of a hidden text field, `TypingField`) — keyboard
 * forwarding wins over page shortcuts, and Shift+Escape is the one reserved
 * way out of the surface. Events in the letterbox margin outside the image
 * do nothing. In pick mode the page is in
 * inspect mode: the forwarded click resolves the pick, and a
 * `browser::pick::hint` per pointer move (at most one per frame, one in
 * flight) drives the client-drawn hover highlight over the image.
 */

/** Wheel deltas accumulate this long before one scroll act goes out: short
 * enough that a flick reads as continuous, long enough that a trackpad's
 * burst of tiny deltas is one round trip, not fifty. */
const SCROLL_FLUSH_MS = 40
const DOUBLE_CLICK_WINDOW_MS = 220
/** Keys forwarded as `browser::act {action:'press'}` (worker key_spec set). */
const PRESS_KEYS: ReadonlySet<string> = new Set([
  'Enter',
  'Tab',
  'Escape',
  'Backspace',
  'Delete',
  'ArrowUp',
  'ArrowDown',
  'ArrowLeft',
  'ArrowRight',
  'Home',
  'End',
  'PageUp',
  'PageDown',
])

interface HintDisplay {
  left: number
  top: number
  width: number
  height: number
  label: string
  dims: string
}

interface RenderedImageRect {
  left: number
  top: number
  width: number
  height: number
}

/**
 * `object-fit: contain` paints the screenshot inside the image element's
 * content box and can leave horizontal or vertical letterboxing. DOM APIs
 * only expose the element box, so derive the centered painted rect from the
 * picture the browser actually painted — its natural pixel size — before
 * translating pointer coordinates. The frame's reported viewport size is
 * the coordinate space the point is then scaled into; deriving the rect from
 * that instead put clicks off whenever a frame's pixels did not match its
 * metadata (the transitional frame after a resize).
 */
function renderedImageRect(img: HTMLImageElement): RenderedImageRect | null {
  const naturalWidth = img.naturalWidth
  const naturalHeight = img.naturalHeight
  if (naturalWidth <= 0 || naturalHeight <= 0) return null
  const box = img.getBoundingClientRect()
  if (box.width <= 0 || box.height <= 0) return null

  const scale = Math.min(box.width / naturalWidth, box.height / naturalHeight)
  const width = naturalWidth * scale
  const height = naturalHeight * scale
  return {
    left: box.left + (box.width - width) / 2,
    top: box.top + (box.height - height) / 2,
    width,
    height,
  }
}

let edgeCanvas: OffscreenCanvasRenderingContext2D | null | undefined

/** Where the pane is larger than the shown frame (it just grew, and the
 * frame of the new size is a moment away), fill it with the page's own
 * colour at that edge, the way a window shows its page background before
 * the page repaints. */
function fillEdges(video: HTMLVideoElement, surface: HTMLElement) {
  const vw = video.videoWidth
  const vh = video.videoHeight
  const box = video.getBoundingClientRect()
  const wider = surface.clientWidth > box.width + 1
  const taller = surface.clientHeight > box.height + 1
  if (vw <= 0 || vh <= 0 || (!wider && !taller)) return
  if (edgeCanvas === undefined) {
    edgeCanvas =
      typeof OffscreenCanvas === 'undefined'
        ? null
        : new OffscreenCanvas(1, 1).getContext('2d', { willReadFrequently: true })
  }
  if (!edgeCanvas) return
  try {
    const x = wider ? vw - 3 : Math.floor(vw / 2)
    const y = wider ? Math.floor(vh / 2) : vh - 3
    edgeCanvas.drawImage(video, x, y, 1, 1, 0, 0, 1, 1)
    const [r, g, b] = edgeCanvas.getImageData(0, 0, 1, 1).data
    surface.style.backgroundColor = `rgb(${r}, ${g}, ${b})`
  } catch {}
}

interface ViewportProps {
  frame: LiveFrame | null
  loading: boolean
  /** What the empty surface says while there is no frame. */
  emptyLabel: string
  /** The live view failed: shown instead of the waiting copy. */
  error?: string | null
  onClickAt: (x: number, y: number, options?: BrowserClickOptions) => void
  onScrollAt: (x: number, y: number, deltaY: number) => void
  onTextInput: (text: string) => void
  onPressKey: (key: string) => void
  requestHint: (x: number, y: number) => Promise<BrowserPickHint | null>
  /** Present while annotating; the frame shown is the frozen one. */
  annotation?: ViewportAnnotation | null
  /** The surface's CSS pixel size, reported as it changes, so the caller can
   * match the live viewport to the pane (no letterboxing). Not called while
   * annotating (the frozen frame must not resize under the pins). */
  onSurfaceResize?: (width: number, height: number) => void
  /** The pointer entered or focus landed on the surface: the pane is in use,
   * so it may claim the shared viewport back (another pane sized it). */
  onEngage?: () => void
  /** The WebRTC live view (connecting or live): its `<video>` sits over the
   * last screencast frame and shows once frames arrive. */
  stream?: LiveStream | null
  /** The stream's frames are on screen: input goes to it raw. */
  streamLive?: boolean
  /** The tab's viewport follows this pane: the live picture is drawn at
   * one CSS pixel per page pixel from the top left, the way a window
   * shows its page, so a resize clips or reveals the edge instead of
   * zooming the whole page until the new frame arrives. */
  anchored?: boolean
}

export function Viewport({
  frame,
  loading,
  emptyLabel,
  error = null,
  onClickAt,
  onScrollAt,
  onTextInput,
  onPressKey,
  requestHint,
  annotation = null,
  onSurfaceResize,
  onEngage,
  stream = null,
  streamLive = false,
  anchored = false,
}: ViewportProps) {
  const surfaceRef = useRef<HTMLDivElement>(null)
  const annotating = annotation !== null
  const imgRef = useRef<HTMLImageElement>(null)
  const videoRef = useRef<HTMLVideoElement>(null)
  // Live over WebRTC: input goes raw to the stream (stream-input.ts) and
  // every act-based handler below stands down.
  const streaming = !!stream && streamLive && !annotating
  const streamingRef = useRef(streaming)
  streamingRef.current = streaming
  useStreamInput(surfaceRef, videoRef, stream, streaming)

  // Focus on the surface goes on to the hidden field that takes the typing.
  // After a touch it stays: the field would open the phone's keyboard at every
  // tap, so there the button does it.
  const typingRef = useRef<HTMLTextAreaElement>(null)
  const touchedRef = useRef(false)
  const [typing, setTyping] = useState(false)
  /** The surface was reached by keyboard, so it shows its focus ring. */
  const [ringed, setRinged] = useState(false)
  const typable = !annotating && !streaming
  const focusTyping = () => typingRef.current?.focus({ preventScroll: true })
  useEffect(() => {
    if (typable && !touchedRef.current && document.activeElement === surfaceRef.current) focusTyping()
    // The stream and annotate mode listen on the surface itself.
    if (!typable && document.activeElement === typingRef.current) surfaceRef.current?.focus({ preventScroll: true })
  }, [typable])
  // The stream paints into this pane's <video>. Annotating swaps the video
  // for a frozen frame and mounts a new one after, so it attaches again.
  useEffect(() => {
    if (!stream || annotating) return
    stream.attach(videoRef.current)
    return () => stream.attach(null)
  }, [stream, annotating])

  // Anchored: the <video> box is the shown frame's own CSS size (its
  // pixels over the stream's density), pinned to the top left. Set on the
  // element directly as frames change size, never through a render.
  const pinned = anchored && !!stream && streamLive && !annotating
  useEffect(() => {
    const video = videoRef.current
    const surface = surfaceRef.current
    if (!pinned || !video || !stream || !surface) return
    const fit = () => {
      if (video.videoWidth <= 0 || video.videoHeight <= 0) return
      const d = stream.densityOf(video.videoWidth, video.videoHeight)
      video.style.width = `${video.videoWidth / d}px`
      video.style.height = `${video.videoHeight / d}px`
      fillEdges(video, surface)
    }
    fit()
    video.addEventListener('resize', fit)
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(() => fillEdges(video, surface))
    observer?.observe(surface)
    return () => {
      video.removeEventListener('resize', fit)
      observer?.disconnect()
      video.style.width = ''
      video.style.height = ''
      surface.style.backgroundColor = ''
    }
  }, [pinned, stream])

  const frameRef = useRef(frame)
  frameRef.current = frame
  const annotatingRef = useRef(annotating)
  annotatingRef.current = annotating
  const onScrollAtRef = useRef(onScrollAt)
  onScrollAtRef.current = onScrollAt

  // Report the surface's CSS pixel size so the caller can size the live
  // viewport to match the pane. Paused while annotating (the frozen frame
  // and its pins must not move); the caller debounces the actual resize.
  const onSurfaceResizeRef = useRef(onSurfaceResize)
  onSurfaceResizeRef.current = onSurfaceResize
  useEffect(() => {
    const surface = surfaceRef.current
    if (!surface || typeof ResizeObserver === 'undefined') return
    const report = () => {
      if (annotatingRef.current) return
      const w = surface.clientWidth
      const h = surface.clientHeight
      if (w > 0 && h > 0) onSurfaceResizeRef.current?.(w, h)
    }
    const observer = new ResizeObserver(report)
    observer.observe(surface)
    report()
    return () => observer.disconnect()
  }, [])

  /** Client point -> page-viewport point, null outside the rendered image. */
  const streamRef = useRef(stream)
  streamRef.current = stream
  const mapToPage = useCallback((clientX: number, clientY: number): { x: number; y: number } | null => {
    if (streamingRef.current && streamRef.current) {
      const pt = streamPoint(videoRef.current, streamRef.current, clientX, clientY)
      return pt ? { x: Math.round(pt.x), y: Math.round(pt.y) } : null
    }
    const current = frameRef.current
    const img = imgRef.current
    if (!current || !img || current.width <= 0 || current.height <= 0) {
      return null
    }
    const rect = renderedImageRect(img)
    if (!rect) return null
    const relX = (clientX - rect.left) / rect.width
    const relY = (clientY - rect.top) / rect.height
    if (relX < 0 || relX > 1 || relY < 0 || relY > 1) return null
    return {
      x: Math.min(current.width - 1, Math.round(relX * current.width)),
      y: Math.min(current.height - 1, Math.round(relY * current.height)),
    }
  }, [])

  // Single vs double click: a first click waits out the double-click window
  // so a dblclick can replace it with one click_count:2 act.
  const pendingClickRef = useRef<number | undefined>(undefined)
  const clearPendingClick = useCallback(() => {
    window.clearTimeout(pendingClickRef.current)
    pendingClickRef.current = undefined
  }, [])
  useEffect(() => clearPendingClick, [clearPendingClick])
  useEffect(() => {
    if (annotating) clearPendingClick()
  }, [annotating, clearPendingClick])

  const handleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (annotating || streamingRef.current) return
    const pt = mapToPage(e.clientX, e.clientY)
    if (!pt) return
    if (e.detail >= 2) {
      clearPendingClick()
      return
    }
    clearPendingClick()
    pendingClickRef.current = window.setTimeout(() => {
      pendingClickRef.current = undefined
      onClickAt(pt.x, pt.y)
    }, DOUBLE_CLICK_WINDOW_MS)
  }

  const handleDoubleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (annotating || streamingRef.current) return
    clearPendingClick()
    const pt = mapToPage(e.clientX, e.clientY)
    if (!pt) return
    onClickAt(pt.x, pt.y, { clickCount: 2 })
  }

  const handleContextMenu = (e: React.MouseEvent<HTMLDivElement>) => {
    if (streamingRef.current) return
    const pt = mapToPage(e.clientX, e.clientY)
    if (!pt) return
    e.preventDefault()
    if (annotating) return
    onClickAt(pt.x, pt.y, { button: 'right' })
  }

  // Wheel forwards as one accumulated scroll act per flush window. Native
  // non-passive listener: React attaches wheel passively, so preventDefault
  // would be ignored through the synthetic event.
  const wheelAccumRef = useRef<{
    delta: number
    pt: { x: number; y: number } | null
    timer: number | undefined
  }>({ delta: 0, pt: null, timer: undefined })
  useEffect(() => {
    const surface = surfaceRef.current
    if (!surface) return
    const accum = wheelAccumRef.current
    const onWheel = (e: WheelEvent) => {
      if (streamingRef.current) return
      const pt = mapToPage(e.clientX, e.clientY)
      if (!pt) return
      e.preventDefault()
      if (annotatingRef.current) return
      const scale = e.deltaMode === 1 ? 16 : 1
      accum.delta += e.deltaY * scale
      accum.pt = pt
      if (accum.timer !== undefined) return
      accum.timer = window.setTimeout(() => {
        accum.timer = undefined
        const { delta, pt: point } = accum
        accum.delta = 0
        accum.pt = null
        if (point && delta !== 0) {
          onScrollAtRef.current(point.x, point.y, Math.round(delta))
        }
      }, SCROLL_FLUSH_MS)
    }
    surface.addEventListener('wheel', onWheel, { passive: false })
    return () => {
      surface.removeEventListener('wheel', onWheel)
      window.clearTimeout(accum.timer)
      accum.timer = undefined
      accum.delta = 0
      accum.pt = null
    }
  }, [mapToPage])

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    // Annotate mode owns the keyboard: Escape bubbles to the page-level
    // listener that exits the mode; nothing forwards to the page.
    if (annotating || streamingRef.current) return
    // The page wants Tab and Escape, which is exactly what a keyboard user
    // needs to leave with. Shift+Escape is reserved as the way out and
    // never reaches the page.
    if (e.key === 'Escape' && e.shiftKey) {
      e.preventDefault()
      e.stopPropagation()
      surfaceRef.current?.blur()
      typingRef.current?.blur()
      return
    }
    // A key an input method is using is not the page's.
    if (e.nativeEvent.isComposing) return
    // The console leaves its shortcuts off in a text field. This one is nobody's
    // to see, so a chord goes on from the surface; AltGr writes a character.
    const chord = e.metaKey || e.ctrlKey || e.altKey
    if (chord && e.target === typingRef.current && !e.getModifierState('AltGraph')) {
      e.stopPropagation()
      const fromSurface = new KeyboardEvent('keydown', e.nativeEvent)
      if (!surfaceRef.current?.dispatchEvent(fromSurface)) e.preventDefault()
      return
    }
    if (e.metaKey || e.ctrlKey || e.altKey) return
    if (PRESS_KEYS.has(e.key)) {
      e.preventDefault()
      e.stopPropagation()
      onPressKey(e.key)
      return
    }
    if (e.key.length === 1) {
      e.stopPropagation()
      // The field reports what the key wrote (`onTyped`).
      if (e.target === typingRef.current) return
      e.preventDefault()
      onTextInput(e.key)
    }
  }

  // Hover hint: while annotating, each pointer move asks the worker what a
  // pin dropped there would point at (at most one request per animation
  // frame, one in flight, always for the newest point; nothing runs while
  // the pointer rests). The highlight box is drawn client-side over the
  // frozen frame (the page under it is still live, so the hit-test matches
  // what the frame shows).
  const cursorRef = useRef<{ x: number; y: number } | null>(null)
  const hintSchedulerRef = useRef<HintScheduler | null>(null)
  const [hint, setHint] = useState<HintDisplay | null>(null)

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!annotating) return
    const pt = mapToPage(e.clientX, e.clientY)
    cursorRef.current = pt
    if (!pt) setHint(null)
    hintSchedulerRef.current?.move(pt)
  }

  const handlePointerLeave = () => {
    cursorRef.current = null
    hintSchedulerRef.current?.move(null)
    setHint(null)
  }

  useEffect(() => {
    if (!annotating) {
      cursorRef.current = null
      setHint(null)
      return
    }
    let cancelled = false
    const scheduler = createHintScheduler({
      request: requestHint,
      onResult: (res) => {
        if (cancelled) return
        if (!cursorRef.current || !res?.hit || !res.bounds) {
          setHint(null)
          return
        }
        const current = frameRef.current
        const img = imgRef.current
        const surface = surfaceRef.current
        if (!current || !img || !surface || current.width <= 0) {
          setHint(null)
          return
        }
        const imgRect = renderedImageRect(img)
        const surfaceRect = surface.getBoundingClientRect()
        if (!imgRect) {
          setHint(null)
          return
        }
        const scaleX = imgRect.width / current.width
        const scaleY = imgRect.height / current.height
        setHint({
          left: imgRect.left - surfaceRect.left + res.bounds.x * scaleX,
          top: imgRect.top - surfaceRect.top + res.bounds.y * scaleY,
          width: res.bounds.width * scaleX,
          height: res.bounds.height * scaleY,
          label: elementLabel(res.tag, res.id, res.classes),
          dims: `${Math.round(res.bounds.width)}x${Math.round(res.bounds.height)}`,
        })
      },
    })
    hintSchedulerRef.current = scheduler
    return () => {
      cancelled = true
      scheduler.dispose()
      if (hintSchedulerRef.current === scheduler) hintSchedulerRef.current = null
      setHint(null)
    }
  }, [annotating, requestHint])

  return (
    <div
      ref={surfaceRef}
      role="application"
      // biome-ignore lint/a11y/noNoninteractiveTabindex: a live remote-browser surface forwarding raw mouse/keyboard input; focus is how typing reaches the page
      tabIndex={0}
      aria-label={
        annotating
          ? 'browser viewport, annotate mode: click an element to drop a numbered pin on the frozen view'
          : 'browser viewport: clicks, scrolling, and typing forward to the page'
      }
      onPointerDown={(e) => {
        if ((e.target as HTMLElement).closest('[data-annotation-pin], [data-annotation-callout]')) return
        touchedRef.current = e.pointerType !== 'mouse'
        // A tap beside the open keyboard leaves it open.
        if (document.activeElement === typingRef.current) return
        setRinged(false)
        // Straight to the field: the surface may have had the focus since a tap.
        if (typable && !touchedRef.current) focusTyping()
        else surfaceRef.current?.focus()
      }}
      onMouseDown={(e) => {
        if (document.activeElement === typingRef.current) e.preventDefault()
      }}
      onClick={handleClick}
      onDoubleClick={handleDoubleClick}
      onContextMenu={handleContextMenu}
      onPointerMove={handlePointerMove}
      onPointerEnter={() => onEngage?.()}
      onFocus={(e) => {
        onEngage?.()
        if (e.target !== surfaceRef.current || !typable || touchedRef.current) return
        setRinged(surfaceRef.current.matches(':focus-visible'))
        focusTyping()
      }}
      onPointerLeave={handlePointerLeave}
      onKeyDown={handleKeyDown}
      onPaste={(e) => {
        // Cmd/Ctrl+V is left to the browser (chords never forward), so the
        // clipboard arrives here as a paste event: forward it as typed text.
        if (annotating || streamingRef.current) return
        const text = e.clipboardData.getData('text/plain')
        if (!text) return
        e.preventDefault()
        onTextInput(text)
      }}
      className={cn(
        'br-ui-vp',
        annotating && 'is-annotating',
        streaming && 'is-streaming',
        typing && ringed && 'is-ringed',
      )}
    >
      {frame && annotation && ConsoleUi.AnnotationLayer ? (
        <ConsoleUi.AnnotationLayer
          annotations={annotation.annotations}
          image={{ width: frame.width, height: frame.height }}
          active
          selectedId={annotation.selectedId}
          onAdd={annotation.onAdd}
          onSelect={annotation.onSelect}
          onMove={annotation.onMove}
          onRemove={annotation.onRemove}
          onNote={annotation.onNote}
          tool={annotation.tool}
          onAddShape={annotation.onAddShape}
          onResizeShape={annotation.onResizeShape}
          onEndShape={annotation.onEndShape}
          className="br-ui-vp-annot"
        >
          <img
            ref={imgRef}
            src={frame.dataUrl}
            alt="frozen view of the current page"
            draggable={false}
            className="br-ui-vp-img"
          />
        </ConsoleUi.AnnotationLayer>
      ) : frame || stream ? (
        <>
          {frame ? (
            <img
              ref={imgRef}
              src={frame.dataUrl}
              alt="live view of the current page"
              draggable={false}
              className="br-ui-vp-img"
            />
          ) : null}
          {stream ? (
            <video
              ref={videoRef}
              aria-label="live view of the current page"
              muted
              playsInline
              autoPlay
              disablePictureInPicture
              disableRemotePlayback
              className={cn('br-ui-vp-video', streamLive && 'is-live', pinned && 'is-anchored')}
            />
          ) : null}
          {!frame && !streamLive ? (
            <div className="br-ui-vp-loading br-ui-vp-loading-over" role="status">
              <LoaderCircle size={16} aria-hidden className={uiClasses.spin} />
              <span>{emptyLabel}</span>
            </div>
          ) : null}
        </>
      ) : (
        error ? (
          <div className="br-ui-vp-empty">
            <ConsoleUi.StatusPanel variant="alert" headline="Live view failed" detail={error} />
          </div>
        ) : (
          <div className="br-ui-vp-loading" role="status">
            {loading ? <LoaderCircle size={16} aria-hidden className={uiClasses.spin} /> : null}
            <span>{emptyLabel}</span>
          </div>
        )
      )}
      <TypingField
        fieldRef={typingRef}
        touch={() => touchedRef.current}
        onTyped={(typed) => ('text' in typed ? onTextInput(typed.text) : onPressKey(typed.key))}
        onFocusChange={setTyping}
      />
      {typable && frame ? (
        <button
          type="button"
          className="br-ui-vp-keyboard"
          aria-label="keyboard"
          aria-pressed={typing}
          // Before the surface hears of it: the tap is the button's alone.
          onPointerDown={(e) => {
            e.stopPropagation()
            touchedRef.current = e.pointerType !== 'mouse'
          }}
          onMouseDown={(e) => {
            e.preventDefault()
            e.stopPropagation()
          }}
          onClick={(e) => {
            e.stopPropagation()
            if (typing) typingRef.current?.blur()
            else focusTyping()
          }}
          onDoubleClick={(e) => e.stopPropagation()}
          onContextMenu={(e) => e.stopPropagation()}
          onKeyDown={(e) => e.stopPropagation()}
        >
          <Keyboard size={16} aria-hidden />
        </button>
      ) : null}
      {hint ? (
        <div
          aria-hidden
          className="br-ui-vp-hint"
          style={{
            left: hint.left,
            top: hint.top,
            width: hint.width,
            height: hint.height,
          }}
        >
          <span className={cn('br-ui-vp-hint-label', hint.top >= 22 ? 'above' : 'below')}>
            <span className="br-ui-vp-hint-tag">{hint.label}</span>
            <span className="br-ui-vp-hint-dims">{hint.dims}</span>
          </span>
        </div>
      ) : null}
    </div>
  )
}
