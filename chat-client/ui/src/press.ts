/** What opens the menu of a row that has no room for a button: the other mouse button, its key, or a finger that rests. */

import { type KeyboardEvent, type MouseEvent, type PointerEvent, type TouchEvent, useEffect, useRef } from 'react'

const LONG = 450
const STILL = 8

export function useMenuPress(open: () => void) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const from = useRef({ x: 0, y: 0 })
  const opened = useRef(false)
  const stop = () => clearTimeout(timer.current)
  useEffect(() => () => clearTimeout(timer.current), [])
  /** Not what happens in the menu itself, which is drawn elsewhere and still tells the row. */
  const here = (e: { currentTarget: EventTarget; target: EventTarget }) =>
    (e.currentTarget as Element).contains(e.target as Node)
  return {
    onContextMenu: (e: MouseEvent) => {
      if (!here(e)) return
      e.preventDefault()
      stop()
      opened.current = true
      open()
    },
    onKeyDown: (e: KeyboardEvent) => {
      if (!here(e) || !(e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey))) return
      e.preventDefault()
      open()
    },
    onPointerDown: (e: PointerEvent) => {
      stop()
      opened.current = false
      if (e.pointerType !== 'touch' || !here(e)) return
      from.current = { x: e.clientX, y: e.clientY }
      timer.current = setTimeout(() => {
        opened.current = true
        open()
      }, LONG)
    },
    onPointerMove: (e: PointerEvent) => {
      if (Math.hypot(e.clientX - from.current.x, e.clientY - from.current.y) > STILL) stop()
    },
    onPointerUp: stop,
    onPointerCancel: stop,
    // The finger that opened the menu does not press what is under it as it goes.
    onTouchEnd: (e: TouchEvent) => {
      if (opened.current && e.cancelable) e.preventDefault()
    },
  }
}
