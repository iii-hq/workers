import { type RefObject, useCallback, useEffect, useRef } from 'react'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { isSoftwareKeyboardOpen } from '@/lib/software-keyboard'
import { TOUCH_FIRST_QUERY } from './use-media-query'

/** How far a finger pulls before it means "read back" and not a tap. */
const PULL_PX = 16
/** How long after the finger lifts the page may still change its height: the
 *  keyboard slides away, and the message box can get smaller. */
const SETTLE_MS = 700

/** What brings up a keyboard: no checkbox, button or slider. */
const TEXT_FIELD =
  'textarea, input:not([type=checkbox], [type=radio], [type=button], [type=submit], [type=range], [type=file], [type=color])'

function isTextField(element: Element | null): element is HTMLElement {
  return (
    element instanceof HTMLElement &&
    (element.isContentEditable || element.matches(TEXT_FIELD))
  )
}

/** Whether typing here takes an on-screen keyboard, as far as a page can know. */
function typesOnScreen(): boolean {
  if (shortcutPlatform() === 'mac') return isSoftwareKeyboardOpen()
  return window.matchMedia?.(TOUCH_FIRST_QUERY).matches ?? false
}

/**
 * Pulling the conversation down to read back puts the phone's keyboard away,
 * which covers half of it. Only a finger does: a scroll the page makes itself,
 * a wheel or a pinch leave the message box alone. It only loses the focus, so
 * the draft stays.
 *
 * The focus stays on a laptop with a touchscreen, and on an iPad with a
 * keyboard attached. An Android tablet doesn't tell an attached keyboard from
 * its own.
 *
 * Returns whether such a pull is going on or has just ended. The room of the
 * keyboard brings the end of a chat up to where one reads then, and reaching
 * the end that way is no wish to follow the reply again.
 */
export function usePullHidesKeyboard(
  ref: RefObject<HTMLElement | null>,
): () => boolean {
  /** Until this time (performance.now()); endless while the finger is down. */
  const until = useRef(0)
  useEffect(() => {
    // The numbers, not the `Touch`: Safari may move that along with the finger.
    let start: { x: number; y: number } | null = null
    let lowest = 0
    const settle = () => {
      if (until.current === Number.POSITIVE_INFINITY) {
        until.current = performance.now() + SETTLE_MS
      }
    }
    const begin = (event: TouchEvent) => {
      const [touch, second] = event.touches
      start = null
      if (!touch || second) return
      // A pull whose end never came here is over by now.
      settle()
      lowest = touch.clientY
      if (event.target instanceof Node && ref.current?.contains(event.target)) {
        start = { x: touch.clientX, y: touch.clientY }
      }
    }
    const move = (event: TouchEvent) => {
      const [touch, second] = event.touches
      if (!touch || second) return
      lowest = Math.max(lowest, touch.clientY)
      // Pushed back up: the reader goes to the end themselves.
      if (lowest - touch.clientY > PULL_PX) until.current = 0
      if (!start) return
      const down = touch.clientY - start.y
      const across = Math.abs(touch.clientX - start.x)
      if (down <= PULL_PX || down <= across) return
      start = null
      const field = document.activeElement
      if (!isTextField(field) || ref.current?.contains(field)) return
      if (!typesOnScreen()) return
      until.current = Number.POSITIVE_INFINITY
      // A row that goes away under the finger tells nobody else of its end.
      for (const type of ['touchend', 'touchcancel']) {
        event.target?.addEventListener(type, settle, { once: true })
      }
      field.blur()
    }
    const end = (event: TouchEvent) => {
      if (event.touches.length === 0) settle()
    }
    // On the document: a new chat has no list yet, and a list can come anew.
    const passive = { passive: true }
    document.addEventListener('touchstart', begin, passive)
    document.addEventListener('touchmove', move, passive)
    document.addEventListener('touchend', end, passive)
    document.addEventListener('touchcancel', end, passive)
    return () => {
      document.removeEventListener('touchstart', begin)
      document.removeEventListener('touchmove', move)
      document.removeEventListener('touchend', end)
      document.removeEventListener('touchcancel', end)
    }
  }, [ref])
  return useCallback(() => performance.now() < until.current, [])
}
