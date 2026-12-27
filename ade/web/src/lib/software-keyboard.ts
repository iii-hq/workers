import { TOUCH_FIRST_QUERY } from '@/hooks/use-media-query'

/** Shorter than any on-screen keyboard, taller than a tablet's shortcut bar
 *  or a browser's own bars. */
const KEYBOARD_MIN_HEIGHT = 150

type VirtualKeyboardNavigator = Navigator & {
  /** Chromium's VirtualKeyboard API; its height stays 0 outside overlay mode. */
  readonly virtualKeyboard?: { readonly boundingRect: { height: number } }
}

/**
 * An on-screen keyboard covers part of the page right now. iOS shrinks only
 * the visual viewport for it; Android, with `interactive-widget=resizes-content`
 * (index.html), shrinks both, so nothing shows here.
 */
function isSoftwareKeyboardOpen(): boolean {
  const { virtualKeyboard } = navigator as VirtualKeyboardNavigator
  if (virtualKeyboard && virtualKeyboard.boundingRect.height > 0) return true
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
 * True for an Enter from an on-screen keyboard. It has no Shift+Enter to break
 * a line with, so its Return key has to. ⌘ or Ctrl only comes from real keys.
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
