import {
  type DragEvent,
  type MouseEvent,
  type PointerEvent,
  type TouchEvent,
  useCallback,
  useEffect,
  useRef,
} from 'react'

/** As long as the phone itself waits before it calls a touch a press. */
const HOLD_MS = 450
/** A finger that moved this far is scrolling. */
const SLOP_PX = 10

/**
 * A finger held on a row, as its menu's shortcut. The browser takes the
 * pointer away when the touch becomes a scroll, which ends the wait. The
 * release after a hold opens nothing: its click is swallowed.
 */
export function useLongPress(onHold: () => void, enabled = true) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const from = useRef<{ x: number; y: number } | null>(null)
  const held = useRef(false)
  const onHoldRef = useRef(onHold)
  onHoldRef.current = onHold
  const cancel = useCallback(() => {
    clearTimeout(timer.current)
    from.current = null
  }, [])
  useEffect(() => cancel, [cancel])
  if (!enabled) return {}
  return {
    onPointerDown: (event: PointerEvent) => {
      held.current = false
      if (event.pointerType !== 'touch' || !event.isPrimary) return
      // A press on one of the row's own controls is that control's.
      if ((event.target as HTMLElement).closest('button')) return
      from.current = { x: event.clientX, y: event.clientY }
      clearTimeout(timer.current)
      timer.current = setTimeout(() => {
        from.current = null
        held.current = true
        onHoldRef.current()
      }, HOLD_MS)
    },
    onPointerMove: (event: PointerEvent) => {
      const start = from.current
      if (!start) return
      if (
        Math.hypot(event.clientX - start.x, event.clientY - start.y) > SLOP_PX
      )
        cancel()
    },
    onPointerUp: cancel,
    onPointerCancel: cancel,
    onTouchEnd: (event: TouchEvent) => {
      // No click follows, so the sheet that just opened isn't dismissed by it.
      if (held.current && event.cancelable) event.preventDefault()
    },
    onClickCapture: (event: MouseEvent) => {
      if (!held.current) return
      held.current = false
      event.preventDefault()
      event.stopPropagation()
    },
    // A phone starts to drag a held row by itself. Rows move from their menu
    // there; a mouse still drags them.
    onDragStartCapture: (event: DragEvent) => {
      if (!held.current && !from.current) return
      event.preventDefault()
      event.stopPropagation()
    },
    // Android's own menu for a held finger.
    onContextMenu: (event: MouseEvent) => {
      if (held.current || from.current) event.preventDefault()
    },
  }
}
