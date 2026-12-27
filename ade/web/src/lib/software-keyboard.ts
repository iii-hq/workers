import { TOUCH_FIRST_QUERY } from '@/hooks/use-media-query'

/** Shorter than any on-screen keyboard, taller than a tablet's shortcut bar
 *  or a browser's own bars. */
const KEYBOARD_MIN_HEIGHT = 150

/**
 * An on-screen keyboard covers part of the page right now. iOS shrinks only
 * the visual viewport for it; Android, with `interactive-widget=resizes-content`
 * (index.html), shrinks both, so nothing shows here. Neither does an iPad's
 * small floating keyboard, which covers no edge of the page.
 */
export function isSoftwareKeyboardOpen(): boolean {
  const viewport = window.visualViewport
  if (!viewport) return false
  // Times the scale: a pinch-zoom shrinks the visual viewport as well.
  // The larger of the two, for a browser that shrinks `innerHeight` as well.
  const page = Math.max(
    window.innerHeight,
    document.documentElement.clientHeight,
  )
  const covered = page - viewport.height * viewport.scale
  return covered > KEYBOARD_MIN_HEIGHT
}

/**
 * True for an Enter from an on-screen keyboard. Its Shift is for capitals, so
 * its Return has to break the line. ⌘ or Ctrl only comes from real keys.
 *
 * No physical key means an empty `code`, which is how Android is told apart.
 * Dictation and macro tools on a computer send an empty `code` too, and that
 * Enter is a real one, so it only counts where touch is the main pointer. A
 * keyboard attached to a phone or tablet names its key and shows no on-screen
 * one.
 */
export function isSoftwareKeyboardEnter(
  event: KeyboardEvent | React.KeyboardEvent,
): boolean {
  if (event.key !== 'Enter' || event.metaKey || event.ctrlKey) return false
  const touchFirst = window.matchMedia?.(TOUCH_FIRST_QUERY).matches ?? false
  return (touchFirst && event.code === '') || isSoftwareKeyboardOpen()
}
