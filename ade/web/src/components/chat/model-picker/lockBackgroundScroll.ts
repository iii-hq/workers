/**
 * Holds the page still behind the open picker; its lifetime is the popup element's.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
const SCROLLS =
  '[data-model-picker-content], [data-model-picker-effort], [data-model-picker-option-menu], [data-model-picker-manage]'

export function lockBackgroundScroll(popup: HTMLElement | null) {
  if (!popup) return
  const { ownerDocument } = popup
  const preventOutside = (event: Event) => {
    if (event.target instanceof Element) {
      if (event.target.closest(SCROLLS)) return
      // On a phone the picker scrolls as a whole, so also from its footer.
      const whole = event.target.closest('[data-model-picker-docked]')
      if (whole && whole.scrollHeight > whole.clientHeight) return
    }
    event.preventDefault()
  }
  const options = { capture: true, passive: false }
  ownerDocument.addEventListener('wheel', preventOutside, options)
  ownerDocument.addEventListener('touchmove', preventOutside, options)
  return () => {
    ownerDocument.removeEventListener('wheel', preventOutside, options)
    ownerDocument.removeEventListener('touchmove', preventOutside, options)
  }
}
