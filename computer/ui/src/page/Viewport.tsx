import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
} from 'react'
import {
  createTouchRecognizer,
  diffTyped,
  type TouchGesture,
} from '../lib/touchGestures'
import type { LiveFrame } from './useLiveFrames'

/**
 * The desktop viewport: the latest screencast frame scaled to fit the pane
 * (aspect preserved, centered, letterboxed), acting as the desktop itself.
 * Mouse and keyboard map from the rendered image rect into desktop pixel
 * space, so the mapping survives any pane size: clicks, double clicks, right
 * clicks, wheel scroll, and (while the surface is focused) typing and special
 * keys all forward as `computer::act`. Events in the letterbox margin outside
 * the image do nothing.
 *
 * Touch and pen go through the touch recognizer instead (tap, hold, drag, two
 * fingers to scroll; see lib/touchGestures), and a phone types through a
 * hidden text field the status bar's keyboard button focuses, since a soft
 * keyboard only opens for a text field.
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

/**
 * What the hidden field holds between keystrokes: something for a soft
 * keyboard's backspace to erase (an empty field reports no backspace on
 * Android), and line breaks rather than spaces or letters, so neither
 * autocorrect nor iOS's double-space period sees a word to work on.
 */
const TYPING_SENTINEL = '\n\n\n\n'

export interface ViewportHandle {
  /** Opens the soft keyboard, or closes it when it is open. */
  toggleKeyboard(): void
}

interface ViewportProps {
  frame: LiveFrame | null
  loading: boolean
  error: string | null
  /** Input forwarding is off until a session is selected and interactive. */
  interactive: boolean
  onClickAt: (x: number, y: number, button: 'left' | 'right') => void
  onDoubleClickAt: (x: number, y: number) => void
  onScrollAt: (x: number, y: number, notches: number) => void
  onDrag: (from: { x: number; y: number }, to: { x: number; y: number }) => void
  onTextInput: (text: string) => void
  onPressKeys: (keys: string[]) => void
  /** The soft keyboard opened or closed (the hidden field took or lost focus). */
  onKeyboardChange?: (open: boolean) => void
}

export const Viewport = forwardRef(ViewportSurface)

function ViewportSurface(
  {
    frame,
    loading,
    error,
    interactive,
    onClickAt,
    onDoubleClickAt,
    onScrollAt,
    onDrag,
    onTextInput,
    onPressKeys,
    onKeyboardChange,
  }: ViewportProps,
  ref: React.ForwardedRef<ViewportHandle>,
) {
  const surfaceRef = useRef<HTMLDivElement>(null)
  const imgRef = useRef<HTMLImageElement>(null)
  const typingRef = useRef<HTMLTextAreaElement>(null)

  const frameRef = useRef(frame)
  frameRef.current = frame
  const interactiveRef = useRef(interactive)
  interactiveRef.current = interactive
  const onScrollAtRef = useRef(onScrollAt)
  onScrollAtRef.current = onScrollAt
  const onDragRef = useRef(onDrag)
  onDragRef.current = onDrag
  // The touch recognizer lives across renders; it reads the newest callbacks.
  const actionsRef = useRef({ onClickAt, onDoubleClickAt })
  actionsRef.current = { onClickAt, onDoubleClickAt }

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

  const recognizerRef = useRef<ReturnType<typeof createTouchRecognizer> | null>(
    null,
  )
  useEffect(() => {
    const scroll = touchScrollRef.current
    const onGesture = (g: TouchGesture) => {
      if (!interactiveRef.current) return
      const { onClickAt: click, onDoubleClickAt: doubleClick } =
        actionsRef.current
      switch (g.kind) {
        case 'click':
        case 'right_click':
        case 'double_click': {
          const pt = mapToDesktop(g.at.x, g.at.y, true)
          if (!pt) return
          if (g.kind === 'double_click') doubleClick(pt.x, pt.y)
          else click(pt.x, pt.y, g.kind === 'click' ? 'left' : 'right')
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
          if (!pt) return
          scroll.notches += g.notches
          scroll.pt = pt
          if (scroll.timer !== undefined) return
          scroll.timer = window.setTimeout(() => {
            scroll.timer = undefined
            const { notches, pt: point } = scroll
            scroll.notches = 0
            scroll.pt = null
            if (point && notches !== 0) {
              onScrollAtRef.current(point.x, point.y, notches)
            }
          }, TOUCH_SCROLL_FLUSH_MS)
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
  }, [mapToDesktop])

  /** Touch and pen pointers the recognizer is following. */
  const touchPointersRef = useRef(new Set<number>())

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    lastPointerRef.current = e.pointerType
    if (e.pointerType === 'mouse') {
      surfaceRef.current?.focus()
      return
    }
    // A gesture starts on the image; a first finger in the letterbox is not
    // aimed at the desktop. A second finger may land anywhere.
    if (!interactive) return
    const point = { x: e.clientX, y: e.clientY }
    const first = !touchPointersRef.current.size
    if (first && !mapToDesktop(point.x, point.y)) return
    touchPointersRef.current.add(e.pointerId)
    recognizerRef.current?.down(e.pointerId, point)
  }

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!touchPointersRef.current.has(e.pointerId)) return
    recognizerRef.current?.move(e.pointerId, { x: e.clientX, y: e.clientY })
  }
  const handlePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!touchPointersRef.current.delete(e.pointerId)) return
    recognizerRef.current?.up(e.pointerId, { x: e.clientX, y: e.clientY })
  }
  const handlePointerCancel = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!touchPointersRef.current.delete(e.pointerId)) return
    recognizerRef.current?.cancel(e.pointerId)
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
  // replays on the desktop, and the field goes back to the sentinel.
  const typedRef = useRef(TYPING_SENTINEL)
  const composingRef = useRef(false)
  const keyboardOpenRef = useRef(false)
  const resetTyping = useCallback(() => {
    const field = typingRef.current
    if (!field) return
    field.value = TYPING_SENTINEL
    field.setSelectionRange(TYPING_SENTINEL.length, TYPING_SENTINEL.length)
    typedRef.current = TYPING_SENTINEL
  }, [])

  const replayTyping = (field: HTMLTextAreaElement) => {
    const { erased, typed } = diffTyped(typedRef.current, field.value)
    typedRef.current = field.value
    if (interactive) {
      for (let i = 0; i < erased; i++) onPressKeys(['backspace'])
      typed.split('\n').forEach((line, i) => {
        if (i > 0) onPressKeys(['enter'])
        if (line) onTextInput(line)
      })
    }
    // Mid-composition the keyboard still owns the word; reset once it lands.
    if (!composingRef.current) resetTyping()
  }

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
    }),
    [resetTyping],
  )

  return (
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
      onClick={handleClick}
      onDoubleClick={handleDoubleClick}
      onContextMenu={handleContextMenu}
      onKeyDown={handleKeyDown}
      className={`cp-ui-vp${interactive ? ' is-live' : ''}`}
    >
      {frame ? (
        <img
          ref={imgRef}
          src={frame.dataUrl}
          alt="live view of the desktop"
          draggable={false}
          className="cp-ui-vp-img"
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
          onKeyboardChange?.(true)
        }}
        onBlur={() => {
          keyboardOpenRef.current = false
          onKeyboardChange?.(false)
        }}
      />
    </div>
  )
}
