import { type RefObject, useCallback, useEffect, useRef } from 'react'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { isSoftwareKeyboardOpen } from '@/lib/software-keyboard'
import { TOUCH_FIRST_QUERY } from './use-media-query'

/** How far a finger pulls before it means "read back" and not a tap. */
const PULL_PX = 16
/** How long after the finger lifts the page may still change its height: the
 *  keyboard slides away, and the message box folds. */
const SETTLE_MS = 700

function isTextField(element: Element | null): element is HTMLElement {
  return (
    element instanceof HTMLTextAreaElement ||
    element instanceof HTMLInputElement ||
    (element instanceof HTMLElement && element.isContentEditable)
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
    const list = ref.current
    if (!list) return
    // The numbers, not the `Touch`: Safari may move that along with the finger.
    let start: { x: number; y: number } | null = null
    const begin = (event: TouchEvent) => {
      const [touch, second] = event.touches
      start = touch && !second ? { x: touch.clientX, y: touch.clientY } : null
    }
    const pull = (event: TouchEvent) => {
      if (!start || event.touches.length !== 1) return
      const down = event.touches[0].clientY - start.y
      const across = Math.abs(event.touches[0].clientX - start.x)
      if (down <= PULL_PX || down <= across) return
      start = null
      const field = document.activeElement
      if (!isTextField(field) || list.contains(field)) return
      if (!typesOnScreen()) return
      until.current = Number.POSITIVE_INFINITY
      field.blur()
    }
    const end = (event: TouchEvent) => {
      if (event.touches.length === 0 && until.current > performance.now()) {
        until.current = performance.now() + SETTLE_MS
      }
    }
    list.addEventListener('touchstart', begin, { passive: true })
    list.addEventListener('touchmove', pull, { passive: true })
    list.addEventListener('touchend', end, { passive: true })
    list.addEventListener('touchcancel', end, { passive: true })
    return () => {
      list.removeEventListener('touchstart', begin)
      list.removeEventListener('touchmove', pull)
      list.removeEventListener('touchend', end)
      list.removeEventListener('touchcancel', end)
    }
  }, [ref])
  return useCallback(() => performance.now() < until.current, [])
}
