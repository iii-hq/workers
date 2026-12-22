import type { Host } from '@iii-dev/console-ui'
import { MousePointerClick, RefreshCw } from '@iii-workers/icons'
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { TYPING_SENTINEL, typedEdits } from '../lib/softKeyboard'
import {
  createTouchRecognizer,
  type Point,
  type TouchGesture,
} from '../lib/touchGestures'
import {
  createTrackpadRecognizer,
  pointerTravel,
  type TrackpadGesture,
} from '../lib/trackpadGestures'
import {
  type AlignY,
  type Box,
  clampView,
  FIT,
  nearestVisible,
  type Size,
  type ZoomView,
  zoomView,
} from '../lib/zoom'
import { useLiveFrames } from './useLiveFrames'

/**
 * The desktop viewport: the latest screencast frame scaled to fit the pane
 * (aspect preserved, centered, letterboxed), acting as the desktop itself.
 * Mouse and keyboard map from the rendered image rect into desktop pixel
 * space, so the mapping survives any pane size: clicks, double clicks, right
 * clicks, wheel scroll, and (while the surface is focused) typing and special
 * keys all forward as `computer::act`. Events in the letterbox margin outside
 * the image do nothing.
 *
 * Touch and pen go through one of two recognizers, as the page's pointer
 * mode says. Touch (lib/touchGestures): the picture is the desktop, a tap
 * clicks where it lands. Trackpad (lib/trackpadGestures): the whole surface
 * is a trackpad, the picture sits at the top with the pad's hints in the
 * room below it (none in landscape, where the picture is the pad), a drawn
 * pointer follows the finger's travel and every action lands where it is.
 * A phone types through a hidden text field the status bar's keyboard
 * button focuses, since a soft keyboard only opens for a text field. A pinch
 * zooms the picture, not the desktop (lib/zoom): input maps through the
 * zoomed image all the same, and a zoomed picture follows the pointer.
 *
 * The viewport follows its session's frames itself (useLiveFrames), so a
 * new frame repaints this component and nothing around it. While the page's
 * connection is down it says so over the picture and sends nothing.
 */

const SCROLL_FLUSH_MS = 150
/** Touch scroll notches batch into one act per this window. */
const TOUCH_SCROLL_FLUSH_MS = 80
/** Wheel pixels per scroll notch handed to `act`. */
const SCROLL_PIXELS_PER_NOTCH = 60
const DOUBLE_CLICK_WINDOW_MS = 220
/** Keys forwarded as `computer::act {action:'press'}` (worker key names). */
const PRESS_KEYS: Record<string, string> = {
  Enter: 'enter',
  Tab: 'tab',
  Escape: 'escape',
  Backspace: 'backspace',
  Delete: 'delete',
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
  Home: 'home',
  End: 'end',
  PageUp: 'pageup',
  PageDown: 'pagedown',
}

/**
 * Modifier names for a chord. Shift counts only alongside another modifier or
 * a named key: shift+a on its own is simply the character A, which types.
 */
function chordModifiers(
  e: React.KeyboardEvent<Element>,
  named: boolean,
): string[] {
  const modifiers: string[] = []
  if (e.metaKey) modifiers.push('cmd')
  if (e.ctrlKey) modifiers.push('ctrl')
  if (e.altKey) modifiers.push('alt')
  if (e.shiftKey && (modifiers.length > 0 || named)) modifiers.push('shift')
  return modifiers
}

/**
 * The key a chord carries, read off the physical key rather than the produced
 * character: alt+c reports 'ç' on macOS, and the desktop wants 'c'.
 */
function chordKeyName(e: React.KeyboardEvent<Element>): string {
  const physical = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code)
  return (physical?.[1] ?? physical?.[2] ?? e.key).toLowerCase()
}

/** The desktop pointer's margin from a zoomed picture's visible edge. */
const FOLLOW_MARGIN_PX = 24

/**
 * How far the visual viewport shrinks when a soft keyboard opens, at least;
 * and how close to its height before the keyboard it grows back once the
 * keyboard is gone (Android's back gesture hides it without a blur).
 */
const KEYBOARD_SHOWN_PX = 120
const KEYBOARD_GONE_PX = 40

export interface ViewportHandle {
  /** Opens the soft keyboard, or closes it when it is open. */
  toggleKeyboard(): void
  /** Zooms the picture back out to fit the pane. */
  fitZoom(): void
}

/** How touch drives the desktop: the picture itself, or a trackpad. */
export type PointerMode = 'touch' | 'trackpad'

interface ViewportProps {
  host: Host
  /** The desktop shown; its screencast runs while the viewport is mounted. */
  sessionId: string
  /** Input forwarding is off until a session is selected and interactive. */
  interactive: boolean
  /** `repeat`: a quick second tap on the first one's spot (a double tap). */
  onClickAt: (
    x: number,
    y: number,
    button: 'left' | 'right',
    repeat?: boolean,
  ) => void
  onDoubleClickAt: (x: number, y: number) => void
  onScrollAt: (x: number, y: number, notches: number) => void
  onDrag: (from: { x: number; y: number }, to: { x: number; y: number }) => void
  onTextInput: (text: string) => void
  onPressKeys: (keys: string[]) => void
  /** The soft keyboard opened or closed (the hidden field took or lost focus). */
  onKeyboardChange?: (open: boolean) => void
  /** The picture's zoom, to one decimal (1 = fit). */
  onZoomChange?: (scale: number) => void
  /** Touch and pen: the desktop under the finger, or a trackpad. */
  pointerMode: PointerMode
  /**
   * The picture's size at fit against the desktop's, to two decimals (0.3 =
   * a third of its real size): the page picks the pointer mode by it.
   */
  onFitScaleChange?: (scale: number) => void
}

export const Viewport = forwardRef(ViewportSurface)

function ViewportSurface(
  {
    host,
    sessionId,
    interactive: interactiveProp,
    onClickAt,
    onDoubleClickAt,
    onScrollAt,
    onDrag,
    onTextInput,
    onPressKeys,
    onKeyboardChange,
    onZoomChange,
    pointerMode,
    onFitScaleChange,
  }: ViewportProps,
  ref: React.ForwardedRef<ViewportHandle>,
) {
  const { frame, loading, error, connected } = useLiveFrames(
    host,
    sessionId,
    true,
  )
  // Nothing goes out while the connection is down: an act sent then would
  // land on a desktop that has moved on since the picture shown.
  const interactive = interactiveProp && connected
  const surfaceRef = useRef<HTMLDivElement>(null)
  const imgRef = useRef<HTMLImageElement>(null)
  const typingRef = useRef<HTMLTextAreaElement>(null)
  /** The hidden field has focus, so the soft keyboard is (or should be) up. */
  const keyboardOpenRef = useRef(false)
  const onKeyboardChangeRef = useRef(onKeyboardChange)
  onKeyboardChangeRef.current = onKeyboardChange

  const frameRef = useRef(frame)
  frameRef.current = frame
  const interactiveRef = useRef(interactive)
  interactiveRef.current = interactive
  const onScrollAtRef = useRef(onScrollAt)
  onScrollAtRef.current = onScrollAt
  const onDragRef = useRef(onDrag)
  onDragRef.current = onDrag
  // The recognizers live across renders; they read the newest callbacks.
  const actionsRef = useRef({ onClickAt })
  actionsRef.current = { onClickAt }
  const trackpad = pointerMode === 'trackpad'
  const trackpadRef = useRef(trackpad)
  trackpadRef.current = trackpad
  /** A zoomed picture smaller than the pane: centred, or at the top. */
  const alignY = (): AlignY => (trackpadRef.current ? 'start' : 'center')

  /**
   * Client point → desktop pixel, null outside the rendered image. With
   * `clamp`, a point outside lands on the nearest edge instead (a drag that
   * ends past the image still ends on the desktop).
   */
  const mapToDesktop = useCallback(
    (
      clientX: number,
      clientY: number,
      clamp = false,
    ): { x: number; y: number } | null => {
      const current = frameRef.current
      const img = imgRef.current
      if (!current || !img || current.width <= 0 || current.height <= 0) {
        return null
      }
      const rect = img.getBoundingClientRect()
      if (rect.width <= 0 || rect.height <= 0) return null
      let relX = (clientX - rect.left) / rect.width
      let relY = (clientY - rect.top) / rect.height
      if (clamp) {
        relX = Math.min(1, Math.max(0, relX))
        relY = Math.min(1, Math.max(0, relY))
      }
      if (relX < 0 || relX > 1 || relY < 0 || relY > 1) return null
      // The far edge rounds up to width/height, one past the last pixel.
      return {
        x: Math.min(current.width - 1, Math.round(relX * current.width)),
        y: Math.min(current.height - 1, Math.round(relY * current.height)),
      }
    },
    [],
  )

  // Single vs double click: a first click waits out the double-click window so
  // a dblclick can replace it with one double_click act.
  const pendingClickRef = useRef<number | undefined>(undefined)
  const clearPendingClick = useCallback(() => {
    window.clearTimeout(pendingClickRef.current)
    pendingClickRef.current = undefined
  }, [])
  useEffect(() => clearPendingClick, [clearPendingClick])

  // Which kind of pointer last went down: touch and pen run through the
  // recognizer, so the click events a browser derives from them are ignored.
  const lastPointerRef = useRef('mouse')
  const fromMouse = () => lastPointerRef.current === 'mouse'

  const handleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!interactive || !fromMouse()) return
    const pt = mapToDesktop(e.clientX, e.clientY)
    if (!pt) return
    if (e.detail >= 2) {
      clearPendingClick()
      return
    }
    clearPendingClick()
    pendingClickRef.current = window.setTimeout(() => {
      pendingClickRef.current = undefined
      onClickAt(pt.x, pt.y, 'left')
    }, DOUBLE_CLICK_WINDOW_MS)
  }

  const handleDoubleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!interactive || !fromMouse()) return
    clearPendingClick()
    const pt = mapToDesktop(e.clientX, e.clientY)
    if (!pt) return
    onDoubleClickAt(pt.x, pt.y)
  }

  const handleContextMenu = (e: React.MouseEvent<HTMLDivElement>) => {
    const pt = mapToDesktop(e.clientX, e.clientY)
    if (!pt) return
    e.preventDefault()
    if (!interactive || !fromMouse()) return
    onClickAt(pt.x, pt.y, 'right')
  }

  // Touch scroll: the recognizer hands notches as the fingers travel; they
  // batch into one scroll act per short window.
  const touchScrollRef = useRef<{
    notches: number
    pt: { x: number; y: number } | null
    timer: number | undefined
  }>({ notches: 0, pt: null, timer: undefined })

  // The picture's zoom: a CSS transform on the image, so the image's own
  // bounding rect (what mapToDesktop reads) is the zoomed one.
  const [zoom, setZoom] = useState<ZoomView>(FIT)
  /** The surface's inner box and the fitted image in it, unzoomed. */
  const zoomGeometry = useCallback(() => {
    const surface = surfaceRef.current
    const img = imgRef.current
    if (!surface || !img) return null
    const rect = surface.getBoundingClientRect()
    return {
      origin: {
        x: rect.left + surface.clientLeft,
        y: rect.top + surface.clientTop,
      },
      size: { width: surface.clientWidth, height: surface.clientHeight },
      image: {
        left: img.offsetLeft,
        top: img.offsetTop,
        width: img.offsetWidth,
        height: img.offsetHeight,
      },
    }
  }, [])
  const zoomRef = useRef(zoom)
  zoomRef.current = zoom
  // The other mode lays the picture out elsewhere (centred, or at the top):
  // its zoom starts over at fit.
  const laidOutForRef = useRef(trackpad)
  useEffect(() => {
    if (laidOutForRef.current === trackpad) return
    laidOutForRef.current = trackpad
    setZoom(FIT)
  }, [trackpad])
  // The page shows the level and the way back (in its status bar, off the
  // picture: a control over the picture would hide the desktop under it).
  const zoomLevel = Math.round(zoom.scale * 10) / 10
  const onZoomChangeRef = useRef(onZoomChange)
  onZoomChangeRef.current = onZoomChange
  useEffect(() => onZoomChangeRef.current?.(zoomLevel), [zoomLevel])
  // The picture's size at fit, for the page's choice of pointer mode.
  const onFitScaleChangeRef = useRef(onFitScaleChange)
  onFitScaleChangeRef.current = onFitScaleChange
  const fitScaleRef = useRef(0)
  const reportFitScale = useCallback(() => {
    const img = imgRef.current
    const current = frameRef.current
    if (!img || !current || current.width <= 0 || img.offsetWidth <= 0) return
    const scale = Math.round((img.offsetWidth / current.width) * 100) / 100
    if (scale === fitScaleRef.current) return
    fitScaleRef.current = scale
    onFitScaleChangeRef.current?.(scale)
  }, [])

  // Trackpad mode: where the desktop pointer is, in desktop pixels (kept
  // fractional so slow slides add up), and the arrow drawn there.
  const pointerRef = useRef<{ x: number; y: number } | null>(null)
  const cursorRef = useRef<HTMLDivElement>(null)
  /** Where a held finger's drag started. */
  const dragFromRef = useRef<{ x: number; y: number } | null>(null)
  const placeCursor = useCallback(() => {
    const cursor = cursorRef.current
    if (!cursor) return
    const surface = surfaceRef.current
    const img = imgRef.current
    const current = frameRef.current
    if (!trackpadRef.current || !surface || !img || !current) {
      cursor.hidden = true
      return
    }
    // The pointer starts in the middle, drawn before any slide, and stays on
    // the desktop when its resolution shrinks.
    pointerRef.current ??= { x: current.width / 2, y: current.height / 2 }
    const at = pointerRef.current
    at.x = Math.min(current.width - 1, at.x)
    at.y = Math.min(current.height - 1, at.y)
    const picture = img.getBoundingClientRect()
    const box = surface.getBoundingClientRect()
    const x =
      picture.left -
      box.left -
      surface.clientLeft +
      (at.x / current.width) * picture.width
    const y =
      picture.top -
      box.top -
      surface.clientTop +
      (at.y / current.height) * picture.height
    cursor.hidden = false
    cursor.style.transform = `translate(${x}px, ${y}px)`
  }, [])
  /**
   * Show a new zoom. The pinch or the resize decides what is in sight and
   * the trackpad's pointer comes along: a tap acts where it is drawn, so it
   * is never left out of view.
   */
  const showView = useCallback(
    (next: ZoomView, { image, size }: { image: Box; size: Size }) => {
      zoomRef.current = next
      setZoom(next)
      const at = pointerRef.current
      const current = frameRef.current
      if (!trackpadRef.current || !at || !current) return
      const spot = nearestVisible(
        { x: at.x / current.width, y: at.y / current.height },
        next,
        image,
        size,
        FOLLOW_MARGIN_PX,
      )
      at.x = Math.min(current.width - 1, spot.x * current.width)
      at.y = Math.min(current.height - 1, spot.y * current.height)
    },
    [],
  )
  /**
   * A zoomed picture pans to keep the pointer in sight: the finger is on the
   * pad, not on the spot it aims at.
   */
  const followPointer = useCallback(() => {
    // From the zoom model, not the drawn picture: several moves can land
    // before the next render, and each must start from the last one's pan.
    const view = zoomRef.current
    const current = frameRef.current
    const at = pointerRef.current
    const geometry = zoomGeometry()
    if (view.scale <= 1 || !current || !at || !geometry) return
    const { image, size } = geometry
    const x =
      image.left + view.x + (at.x / current.width) * image.width * view.scale
    const y =
      image.top + view.y + (at.y / current.height) * image.height * view.scale
    const margin = Math.min(FOLLOW_MARGIN_PX, size.width / 4, size.height / 4)
    const shift = (pos: number, room: number) =>
      pos < margin
        ? margin - pos
        : pos > room - margin
          ? room - margin - pos
          : 0
    const dx = shift(x, size.width)
    const dy = shift(y, size.height)
    if (dx === 0 && dy === 0) return
    const next = clampView(
      { ...view, x: view.x + dx, y: view.y + dy },
      image,
      size,
      alignY(),
    )
    zoomRef.current = next
    setZoom(next)
  }, [zoomGeometry])
  // Every render may have moved the picture (a frame, a zoom, a resize).
  useLayoutEffect(() => {
    placeCursor()
    reportFitScale()
  })

  // The pane or the picture changed size (a rotation, a new resolution): the
  // zoom stays, kept inside the new bounds.
  const hasFrame = frame !== null
  useEffect(() => {
    const surface = surfaceRef.current
    if (!surface || !hasFrame) return
    const observer = new ResizeObserver(() => {
      const geometry = zoomGeometry()
      if (geometry) {
        showView(
          clampView(zoomRef.current, geometry.image, geometry.size, alignY()),
          geometry,
        )
      }
      placeCursor()
      reportFitScale()
    })
    observer.observe(surface)
    if (imgRef.current) observer.observe(imgRef.current)
    return () => observer.disconnect()
  }, [hasFrame, zoomGeometry, showView, placeCursor, reportFitScale])

  /** One pinch step, the same in both modes. */
  const zoomStep = useCallback(
    (g: { from: Point; to: Point; factor: number }) => {
      const geometry = zoomGeometry()
      if (!geometry) return
      const local = (p: Point) => ({
        x: p.x - geometry.origin.x,
        y: p.y - geometry.origin.y,
      })
      showView(
        zoomView(
          zoomRef.current,
          g.factor,
          local(g.from),
          local(g.to),
          geometry.image,
          geometry.size,
          alignY(),
        ),
        geometry,
      )
    },
    [zoomGeometry, showView],
  )

  /** Scroll notches from either mode batch into one act per short window. */
  const queueScroll = useCallback(
    (pt: { x: number; y: number }, notches: number) => {
      const scroll = touchScrollRef.current
      scroll.notches += notches
      scroll.pt = pt
      if (scroll.timer !== undefined) return
      scroll.timer = window.setTimeout(() => {
        scroll.timer = undefined
        const { notches: total, pt: point } = scroll
        scroll.notches = 0
        scroll.pt = null
        if (point && total !== 0) onScrollAtRef.current(point.x, point.y, total)
      }, TOUCH_SCROLL_FLUSH_MS)
    },
    [],
  )

  const recognizerRef = useRef<ReturnType<typeof createTouchRecognizer> | null>(
    null,
  )
  useEffect(() => {
    const scroll = touchScrollRef.current
    const onGesture = (g: TouchGesture) => {
      // Zooming changes only this page's view: it works while input waits.
      if (g.kind === 'zoom') {
        zoomStep(g)
        return
      }
      if (!interactiveRef.current) return
      switch (g.kind) {
        case 'click':
        case 'right_click': {
          const pt = mapToDesktop(g.at.x, g.at.y, true)
          if (!pt) return
          actionsRef.current.onClickAt(
            pt.x,
            pt.y,
            g.kind === 'click' ? 'left' : 'right',
            g.kind === 'click' && g.repeat === true,
          )
          return
        }
        case 'drag': {
          const from = mapToDesktop(g.from.x, g.from.y, true)
          const to = mapToDesktop(g.to.x, g.to.y, true)
          if (from && to) onDragRef.current(from, to)
          return
        }
        case 'scroll': {
          const pt = mapToDesktop(g.at.x, g.at.y, true)
          if (pt) queueScroll(pt, g.notches)
          return
        }
      }
    }
    const recognizer = createTouchRecognizer(onGesture)
    recognizerRef.current = recognizer
    return () => {
      recognizer.dispose()
      recognizerRef.current = null
      window.clearTimeout(scroll.timer)
      scroll.timer = undefined
      scroll.notches = 0
      scroll.pt = null
    }
  }, [mapToDesktop, zoomStep, queueScroll])

  const trackpadRecognizerRef = useRef<ReturnType<
    typeof createTrackpadRecognizer
  > | null>(null)
  useEffect(() => {
    const cursorState = (state: 'drag' | null) => {
      if (!cursorRef.current) return
      if (state) cursorRef.current.dataset.state = state
      else delete cursorRef.current.dataset.state
    }
    const onGesture = (g: TrackpadGesture) => {
      if (g.kind === 'zoom') {
        zoomStep(g)
        return
      }
      const current = frameRef.current
      const img = imgRef.current
      if (!interactiveRef.current || !current || !img) {
        if (g.kind === 'release') {
          cursorState(null)
          dragFromRef.current = null
        }
        return
      }
      pointerRef.current ??= { x: current.width / 2, y: current.height / 2 }
      const at = pointerRef.current
      const spot = () => ({ x: Math.round(at.x), y: Math.round(at.y) })
      switch (g.kind) {
        case 'move': {
          const drawn = img.getBoundingClientRect().width
          if (drawn <= 0) return
          const step = pointerTravel(g, current.width / drawn)
          at.x = Math.min(current.width - 1, Math.max(0, at.x + step.dx))
          at.y = Math.min(current.height - 1, Math.max(0, at.y + step.dy))
          placeCursor()
          followPointer()
          return
        }
        case 'click': {
          const p = spot()
          actionsRef.current.onClickAt(p.x, p.y, 'left', g.repeat === true)
          return
        }
        case 'right_click': {
          const p = spot()
          actionsRef.current.onClickAt(p.x, p.y, 'right')
          return
        }
        case 'scroll':
          queueScroll(spot(), g.notches)
          return
        case 'hold':
          dragFromRef.current = spot()
          cursorState('drag')
          return
        case 'release': {
          cursorState(null)
          const from = dragFromRef.current
          dragFromRef.current = null
          if (g.dragged && from) {
            // The resolution may have shrunk since the hold.
            const x = Math.min(current.width - 1, from.x)
            const y = Math.min(current.height - 1, from.y)
            onDragRef.current({ x, y }, spot())
          }
          return
        }
      }
    }
    const recognizer = createTrackpadRecognizer(onGesture)
    trackpadRecognizerRef.current = recognizer
    return () => {
      recognizer.dispose()
      trackpadRecognizerRef.current = null
      dragFromRef.current = null
    }
  }, [zoomStep, queueScroll, placeCursor, followPointer])

  /** Touch and pen pointers the recognizer is following. */
  const touchPointersRef = useRef(new Set<number>())
  /** The recognizer the current gesture started in (a mode switch waits). */
  const gestureInRef = useRef<'touch' | 'trackpad'>('touch')
  const recognizer = () =>
    gestureInRef.current === 'trackpad'
      ? trackpadRecognizerRef.current
      : recognizerRef.current

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    // A pen pressed with its barrel (or eraser) button acts like a mouse
    // button: its click and context menu events are the desktop's.
    const mouseLike = e.pointerType === 'mouse' || e.button !== 0
    lastPointerRef.current = mouseLike ? 'mouse' : e.pointerType
    // Focus is how a keyboard reaches the desktop: a hardware one on a
    // tablet or touch laptop too. While the soft keyboard is up, the hidden
    // field keeps focus instead.
    if (mouseLike) {
      surfaceRef.current?.focus()
      return
    }
    if (!keyboardOpenRef.current) {
      surfaceRef.current?.focus({ preventScroll: true })
    }
    // A gesture starts on the image; a first finger in the letterbox is not
    // aimed at the desktop. A second finger may land anywhere. A paused
    // connection still takes touches: a pinch zooms; the rest waits.
    if (!interactiveProp) return
    const point = { x: e.clientX, y: e.clientY }
    const first = !touchPointersRef.current.size
    if (first) gestureInRef.current = trackpad ? 'trackpad' : 'touch'
    // On a trackpad the whole surface is the pad; in Touch mode the gesture
    // starts on the picture.
    if (first && !trackpad && !mapToDesktop(point.x, point.y)) return
    // Its moves and lift come here even off the surface (a pen has no
    // implicit capture, and the image can be swapped mid-gesture).
    try {
      e.currentTarget.setPointerCapture(e.pointerId)
    } catch {
      // The pointer is already gone; its cancel or lift follows.
    }
    touchPointersRef.current.add(e.pointerId)
    recognizer()?.down(e.pointerId, point)
  }

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!touchPointersRef.current.has(e.pointerId)) return
    recognizer()?.move(e.pointerId, { x: e.clientX, y: e.clientY })
  }
  const handlePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!touchPointersRef.current.delete(e.pointerId)) return
    recognizer()?.up(e.pointerId, { x: e.clientX, y: e.clientY })
  }
  // A capture lost before the lift (the browser took the pointer) ends the
  // gesture like a cancel. After a lift the pointer is no longer tracked.
  const handlePointerCancel = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!touchPointersRef.current.delete(e.pointerId)) return
    recognizer()?.cancel(e.pointerId)
  }

  // A touch on the desktop keeps the browser's own reading of it out: no
  // derived mouse events (they would move focus and close the soft
  // keyboard), no long-press callout or text magnifier. Native listener,
  // because React attaches touchstart passively.
  useEffect(() => {
    const surface = surfaceRef.current
    if (!surface) return
    const onTouchStart = (e: TouchEvent) => {
      if (e.cancelable) e.preventDefault()
    }
    surface.addEventListener('touchstart', onTouchStart, { passive: false })
    return () => surface.removeEventListener('touchstart', onTouchStart)
  }, [])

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
      const pt = mapToDesktop(e.clientX, e.clientY)
      if (!pt) return
      e.preventDefault()
      if (!interactiveRef.current) return
      const scale = e.deltaMode === 1 ? 16 : 1
      accum.delta += e.deltaY * scale
      accum.pt = pt
      if (accum.timer !== undefined) return
      accum.timer = window.setTimeout(() => {
        accum.timer = undefined
        const { delta, pt: point } = accum
        accum.delta = 0
        accum.pt = null
        if (!point || delta === 0) return
        const notches = Math.trunc(delta / SCROLL_PIXELS_PER_NOTCH)
        // A short flick still scrolls: round the sub-notch remainder up to 1.
        const amount = notches !== 0 ? notches : delta > 0 ? 1 : -1
        onScrollAtRef.current(point.x, point.y, amount)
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
  }, [mapToDesktop])

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!interactive) return
    // The desktop wants Tab and Escape, which is exactly what a keyboard user
    // needs to leave with. Shift+Escape is reserved as the way out and never
    // reaches the desktop.
    if (e.key === 'Escape' && e.shiftKey) {
      e.preventDefault()
      e.stopPropagation()
      surfaceRef.current?.blur()
      return
    }
    const named = PRESS_KEYS[e.key]
    const modifiers = chordModifiers(e, named !== undefined)

    if (named) {
      e.preventDefault()
      e.stopPropagation()
      onPressKeys([...modifiers, named])
      return
    }
    if (e.key.length !== 1) return
    e.preventDefault()
    e.stopPropagation()
    // A chord (cmd+c) is a hotkey; a bare character is text.
    if (modifiers.length > 0) {
      onPressKeys([...modifiers, chordKeyName(e)])
      return
    }
    onTextInput(e.key)
  }

  // The soft keyboard types into the hidden field; each edit it makes there
  // replays on the desktop (lib/softKeyboard), and the field goes back to the
  // sentinel with the caret at its end.
  const typedRef = useRef(TYPING_SENTINEL)
  const composingRef = useRef(false)
  const resetTyping = useCallback(() => {
    const field = typingRef.current
    if (!field) return
    field.value = TYPING_SENTINEL
    field.setSelectionRange(TYPING_SENTINEL.length, TYPING_SENTINEL.length)
    typedRef.current = TYPING_SENTINEL
  }, [])

  const replayTyping = (field: HTMLTextAreaElement) => {
    const edits = typedEdits(typedRef.current, field.value)
    typedRef.current = field.value
    if (interactive) {
      for (const edit of edits) {
        if (edit.kind === 'press') onPressKeys(edit.keys)
        else onTextInput(edit.text)
      }
    }
    // Mid-composition the keyboard still owns the word; reset once it lands.
    if (!composingRef.current) resetTyping()
  }

  // The caret stays at the end of the field, where the desktop's is: a
  // keyboard that moves it (a cursor glide, select all) is put back. Native
  // listeners, so a selection set by the keyboard is caught as it lands.
  useEffect(() => {
    const field = typingRef.current
    if (!field) return
    const pinCaret = () => {
      if (composingRef.current || document.activeElement !== field) return
      const end = field.value.length
      if (field.selectionStart !== end || field.selectionEnd !== end) {
        field.setSelectionRange(end, end)
      }
    }
    field.addEventListener('select', pinCaret)
    document.addEventListener('selectionchange', pinCaret)
    return () => {
      field.removeEventListener('select', pinCaret)
      document.removeEventListener('selectionchange', pinCaret)
    }
  }, [])

  // Android's back gesture hides the soft keyboard and leaves the field
  // focused: read that off the visual viewport growing back, and blur, so
  // the button shows the keyboard as closed.
  const keyboardBaseRef = useRef({ width: 0, height: 0, shown: false })
  useEffect(() => {
    const viewport = window.visualViewport
    if (!viewport) return
    const onResize = () => {
      const base = keyboardBaseRef.current
      if (!keyboardOpenRef.current) return
      // A rotation changes the height for its own reason: measure again
      // from here, and only blur on a keyboard seen opening since.
      if (viewport.width !== base.width) {
        keyboardBaseRef.current = {
          width: viewport.width,
          height: viewport.height,
          shown: false,
        }
        return
      }
      if (viewport.height < base.height - KEYBOARD_SHOWN_PX) {
        base.shown = true
      } else if (
        base.shown &&
        viewport.height >= base.height - KEYBOARD_GONE_PX
      ) {
        base.shown = false
        typingRef.current?.blur()
      }
    }
    viewport.addEventListener('resize', onResize)
    return () => viewport.removeEventListener('resize', onResize)
  }, [])

  // Unmounted with the keyboard up (the session ended): no blur comes, so
  // tell the page here.
  useEffect(
    () => () => {
      if (keyboardOpenRef.current) onKeyboardChangeRef.current?.(false)
    },
    [],
  )

  const handleTypingKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    // The surface's own handler would send this key a second time.
    e.stopPropagation()
    if (!interactive || e.nativeEvent.isComposing) return
    // Characters, Backspace and Enter edit the field and arrive as input
    // (Android reports most of them as an unidentified key). Keys that edit
    // nothing here, and chords, go straight to the desktop.
    const named = PRESS_KEYS[e.key]
    const modifiers = chordModifiers(e, named !== undefined)
    const edits = e.key === 'Backspace' || e.key === 'Enter'
    if (named && (!edits || modifiers.length > 0)) {
      e.preventDefault()
      onPressKeys([...modifiers, named])
      return
    }
    if (e.key.length === 1 && (e.ctrlKey || e.metaKey || e.altKey)) {
      e.preventDefault()
      onPressKeys([...modifiers, chordKeyName(e)])
    }
  }

  useImperativeHandle(
    ref,
    () => ({
      toggleKeyboard() {
        const field = typingRef.current
        if (!field) return
        if (keyboardOpenRef.current) {
          field.blur()
          return
        }
        resetTyping()
        field.focus({ preventScroll: true })
      },
      fitZoom() {
        setZoom(FIT)
      },
    }),
    [resetTyping],
  )

  const zoomed = zoom.scale > 1
  return (
    <div className="cp-ui-vp-frame">
      <div
        ref={surfaceRef}
        role="application"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a live desktop surface forwarding raw mouse/keyboard input; focus is how typing reaches the desktop
        tabIndex={0}
        aria-label="computer viewport: clicks, scrolling, and typing forward to the desktop"
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerCancel}
        onLostPointerCapture={handlePointerCancel}
        onClick={handleClick}
        onDoubleClick={handleDoubleClick}
        onContextMenu={handleContextMenu}
        onKeyDown={handleKeyDown}
        className={`cp-ui-vp${interactive ? ' is-live' : ''}${trackpad ? ' is-trackpad' : ''}`}
      >
        {frame ? (
          <img
            ref={imgRef}
            src={frame.dataUrl}
            alt="live view of the desktop"
            draggable={false}
            className="cp-ui-vp-img"
            style={
              zoomed
                ? {
                    transform: `translate(${zoom.x}px, ${zoom.y}px) scale(${zoom.scale})`,
                  }
                : undefined
            }
          />
        ) : (
          <p className="cp-ui-vp-empty">
            {error
              ? `live view failed: ${error}`
              : loading
                ? 'waiting for the first frame...'
                : 'no frame yet'}
          </p>
        )}
        {trackpad && frame ? (
          // The room under the picture, where the finger goes. Touches pass
          // through it: the whole surface is the pad.
          <div className="cp-ui-vp-pad" aria-hidden>
            <div className="cp-ui-vp-pad-inner">
              <MousePointerClick size={20} />
              <span className="cp-ui-vp-pad-title">Trackpad</span>
              <span className="cp-ui-vp-pad-detail">
                Slide anywhere to move the pointer. Tap to click.
              </span>
              <span className="cp-ui-vp-pad-chips">
                <span>Two-finger tap · right-click</span>
                <span>Two fingers · scroll</span>
                <span>Hold, then slide · drag</span>
                <span>Pinch · zoom</span>
              </span>
            </div>
          </div>
        ) : null}
        <div ref={cursorRef} className="cp-ui-vp-cursor" hidden aria-hidden>
          <span className="cp-ui-vp-arrow" />
        </div>
        <textarea
          ref={typingRef}
          className="cp-ui-vp-typing"
          aria-label="type on the desktop"
          tabIndex={-1}
          defaultValue={TYPING_SENTINEL}
          autoCapitalize="off"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          onInput={(e) => replayTyping(e.currentTarget)}
          onKeyDown={handleTypingKeyDown}
          onCompositionStart={() => {
            composingRef.current = true
          }}
          onCompositionEnd={(e) => {
            composingRef.current = false
            replayTyping(e.currentTarget)
          }}
          onFocus={() => {
            keyboardOpenRef.current = true
            keyboardBaseRef.current = {
              width: window.visualViewport?.width ?? 0,
              height: window.visualViewport?.height ?? 0,
              shown: false,
            }
            onKeyboardChange?.(true)
          }}
          onBlur={() => {
            keyboardOpenRef.current = false
            onKeyboardChange?.(false)
          }}
        />
      </div>
      {connected ? null : (
        <div className="cp-ui-vp-paused">
          <div className="cp-ui-vp-paused-card" role="status">
            <RefreshCw size={20} aria-hidden />
            <span className="cp-ui-vp-paused-text">
              <span className="cp-ui-vp-paused-title">Reconnecting…</span>
              <span className="cp-ui-vp-paused-detail">
                The picture may be old. Taps and keys do nothing until it is
                live again.
              </span>
            </span>
          </div>
        </div>
      )}
    </div>
  )
}
