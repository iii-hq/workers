/**
 * One Escape does one thing. Whoever acts on it claims it, and nobody acts on
 * one that is claimed, so the window's shortcuts (Stop) only see what nothing
 * closer to the person wanted. Listen on `document`, not on `window`.
 *
 * True when `event` is an Escape that is still free, which it then no longer
 * is. An Escape that ends an input method's composition is never free; Safari
 * marks that one by its code alone.
 */
export function claimEscape(event: KeyboardEvent): boolean {
  if (event.key !== 'Escape' || event.defaultPrevented) return false
  if (event.isComposing || event.keyCode === 229) return false
  event.preventDefault()
  return true
}
