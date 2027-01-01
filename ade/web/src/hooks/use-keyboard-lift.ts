import { type RefObject, useEffect } from 'react'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from './use-media-query'

/** What stays visible of the page above a sheet at its tallest. */
const ABOVE_SHEET_PX = 12

/**
 * Keep a bottom sheet above a phone's keyboard.
 *
 * iOS never resizes the layout viewport for the keyboard, so a sheet fixed
 * to the foot of the screen keeps its buttons under the keys. While the
 * visual viewport is shorter than the layout one, the sheet rises by the
 * part that is covered and is never taller than the part that is not. Where
 * the browser resizes the page itself (Android, `interactive-widget`),
 * nothing is covered and nothing is written. Nor while pinch-zoomed, which
 * also shrinks the visual viewport.
 */
export function useKeyboardLift(ref: RefObject<HTMLElement | null>) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)

  useEffect(() => {
    const node = ref.current
    const viewport =
      typeof window === 'undefined' ? undefined : window.visualViewport
    if (!phone || !node || !viewport) return

    const clear = () => {
      node.style.removeProperty('bottom')
      node.style.removeProperty('max-height')
    }
    const lift = () => {
      const covered =
        document.documentElement.clientHeight -
        viewport.height -
        viewport.offsetTop
      if (viewport.scale > 1.001 || covered <= 1) {
        clear()
        return
      }
      node.style.bottom = `${covered}px`
      node.style.maxHeight = `${viewport.height - ABOVE_SHEET_PX}px`
    }

    lift()
    viewport.addEventListener('resize', lift)
    viewport.addEventListener('scroll', lift)
    return () => {
      viewport.removeEventListener('resize', lift)
      viewport.removeEventListener('scroll', lift)
      clear()
    }
  }, [phone, ref])
}
