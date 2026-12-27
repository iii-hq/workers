import { type RefObject, useEffect } from 'react'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { isSoftwareKeyboardOpen } from '@/lib/software-keyboard'

/** How far a finger pulls before it means "read back" and not a tap. */
const PULL_PX = 16

function isTextField(element: Element | null): element is HTMLElement {
  return (
    element instanceof HTMLTextAreaElement ||
    element instanceof HTMLInputElement ||
    (element instanceof HTMLElement && element.isContentEditable)
  )
}

/**
 * Pulling the conversation down to read back puts the phone's keyboard away,
 * which covers half of it. Only a finger does: a scroll the page makes itself,
 * a wheel or a pinch leave the message box alone. It only loses the focus, so
 * the draft stays.
 *
 * On an iPad with a keyboard attached nothing covers the page, and the focus
 * stays too. Android doesn't tell the two apart.
 */
export function usePullHidesKeyboard(ref: RefObject<HTMLElement | null>): void {
  useEffect(() => {
    const list = ref.current
    if (!list) return
    let start: Touch | null = null
    const begin = (event: TouchEvent) => {
      start = event.touches.length === 1 ? event.touches[0] : null
    }
    const pull = (event: TouchEvent) => {
      if (!start || event.touches.length !== 1) return
      const down = event.touches[0].clientY - start.clientY
      const across = Math.abs(event.touches[0].clientX - start.clientX)
      if (down <= PULL_PX || down <= across) return
      start = null
      const field = document.activeElement
      if (!isTextField(field) || list.contains(field)) return
      if (shortcutPlatform() === 'mac' && !isSoftwareKeyboardOpen()) return
      field.blur()
    }
    list.addEventListener('touchstart', begin, { passive: true })
    list.addEventListener('touchmove', pull, { passive: true })
    return () => {
      list.removeEventListener('touchstart', begin)
      list.removeEventListener('touchmove', pull)
    }
  }, [ref])
}
