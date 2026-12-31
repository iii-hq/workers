import { type RefObject, useEffect, useRef } from 'react'
import { DESKTOP_POINTER_QUERY } from '@/hooks/use-media-query'

const ROW = '.composer-desktop-toolbar, .composer-mobile-toolbar'
/** What a control of the row opens is drawn outside the message box. */
const POPUP = '[role="dialog"], [role="listbox"], [role="menu"]'
const PLUS =
  '[data-chat-options-trigger], [aria-label="attach files, model and settings"]'

const onPage = (node: HTMLElement) =>
  node.isConnected && node.checkVisibility?.() !== false

/**
 * Controls of the row come and go: Stop gives way to the microphone, a choice
 * back at its default to "+". One that goes with the focus on it hands the focus
 * on, or the keyboard would be back at the top of the page.
 */
export function useRowFocus(shellRef: RefObject<HTMLElement | null>): void {
  // Where it stood is noted while it stands there: gone, it has no place.
  const last = useRef<{ control: HTMLElement; sends: boolean } | null>(null)

  useEffect(() => {
    // A drawer the box itself stands in is none of its popups.
    const inPopup = (target: Element) => {
      const popup = target.closest(POPUP)
      return popup !== null && !popup.contains(shellRef.current)
    }
    const onFocus = ({ target }: FocusEvent) => {
      if (!(target instanceof HTMLElement) || inPopup(target)) return
      // Whoever goes on somewhere else stays there, by key or by hand.
      last.current =
        shellRef.current?.contains(target) && target.closest(ROW)
          ? {
              control: target,
              sends: target.closest('.composer-send') !== null,
            }
          : null
    }
    const onPress = ({ target }: PointerEvent) => {
      if (
        target instanceof Element &&
        !inPopup(target) &&
        !last.current?.control.contains(target)
      )
        last.current = null
    }
    document.addEventListener('focusin', onFocus)
    document.addEventListener('pointerdown', onPress, true)
    return () => {
      document.removeEventListener('focusin', onFocus)
      document.removeEventListener('pointerdown', onPress, true)
    }
  }, [shellRef])

  // After every render: any of them can take the control away.
  useEffect(() => {
    if (!last.current) return
    const { control, sends } = last.current
    const frame = requestAnimationFrame(() => {
      const { activeElement, body } = document
      const nowhere =
        !activeElement || activeElement === body || activeElement === control
      // Without a microphone Stop turns into a Send that can't be pressed.
      const stays = onPage(control) && !(sends && control.matches(':disabled'))
      if (last.current?.control !== control || stays || !nowhere) return
      last.current = null
      const shell = shellRef.current
      // Without a keyboard of its own a field would open one on the screen.
      const writes = sends && window.matchMedia(DESKTOP_POINTER_QUERY).matches
      const next = writes
        ? shell?.querySelector<HTMLElement>('.composer-editor')
        : [...(shell?.querySelectorAll<HTMLElement>(PLUS) ?? [])].find(onPage)
      next?.focus()
    })
    return () => cancelAnimationFrame(frame)
  })
}
