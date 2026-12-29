let region: HTMLElement | null = null
let timer: ReturnType<typeof setTimeout> | undefined

/**
 * Say something to a screen reader that people who look see anyway. For code
 * outside of React, and for a control that is gone once it was used, such as
 * a menu's item; a component with words of its own uses `useLiveAnnouncer`.
 */
export function announce(text: string): void {
  if (typeof document === 'undefined') return
  // What is behind an open dialog is hidden from a screen reader.
  const home =
    document.activeElement?.closest('[role="dialog"], [role="alertdialog"]') ??
    document.body
  if (region?.parentElement !== home) {
    region?.remove()
    region = document.createElement('div')
    region.className = 'sr-only'
    region.setAttribute('role', 'status')
    region.setAttribute('aria-live', 'polite')
    home.append(region)
  }
  // Only a change is read, also when the same words come twice.
  const at = region
  at.textContent = ''
  clearTimeout(timer)
  timer = setTimeout(() => {
    at.textContent = text
  }, 100)
}
