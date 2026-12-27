import { type RefObject, useEffect } from 'react'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { isSoftwareKeyboardOpen } from '@/lib/software-keyboard'
import { TOUCH_FIRST_QUERY } from './use-media-query'

/** How far a finger pulls before it means "read back" and not a tap. */
const PULL_PX = 16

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
 */
export function usePullHidesKeyboard(ref: RefObject<HTMLElement | null>): void {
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
      if (typesOnScreen()) field.blur()
    }
    list.addEventListener('touchstart', begin, { passive: true })
    list.addEventListener('touchmove', pull, { passive: true })
    return () => {
      list.removeEventListener('touchstart', begin)
      list.removeEventListener('touchmove', pull)
    }
  }, [ref])
}
