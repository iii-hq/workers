import { useEffect, useState } from 'react'

/**
 * A pointer you aim, on a screen with room for a keyboard that is already
 * there. Width alone would call a tablet in landscape a desktop, and taking
 * focus there raises the on-screen keyboard over whatever you were reading.
 */
export const DESKTOP_POINTER_QUERY = '(hover: hover) and (pointer: fine)'

/**
 * The phone layout: a window under 720px, as the iii app has it, or a touch
 * screen under 1024px. The second is a folding phone opened sideways (951 by
 * 585 on iPhone Duo) or a phone on its side: too low for the desktop's bars,
 * and with nothing to aim its small targets. The `sm:` and `max-sm:` classes
 * (index.css) and the media queries of the stylesheets say the same.
 *
 * Never by height: Android shrinks the page for its keyboard, and the layout
 * would change under what is being typed.
 */
export const MOBILE_LAYOUT_QUERY =
  '(max-width: 719.98px), (pointer: coarse) and (max-width: 1023.98px)'

/** Where a picker is a sheet from the bottom edge rather than a popover at its
 *  button: the phone layout, and every window under `md:`. */
export const SHEET_QUERY =
  '(max-width: 767.98px), (pointer: coarse) and (max-width: 1023.98px)'

/** The desktop layout: every window `MOBILE_LAYOUT_QUERY` leaves. */
export const DESKTOP_LAYOUT_QUERY =
  '(min-width: 1024px), (min-width: 720px) and (not (pointer: coarse))'

/** A phone layout with room for the list beside what it opens, and for the
 *  bar down the left side (`split:`). */
export const SPLIT_LAYOUT_QUERY =
  '(pointer: coarse) and (min-width: 720px) and (max-width: 1023.98px)'

/** Wide enough for the chat header's account chip (chat-projects D138): wider than 768. */
export const WIDE_HEADER_QUERY = '(min-width: 769px)'

/** The reader asked the OS for less motion: presence runs instantly. */
export const REDUCED_MOTION_QUERY = '(prefers-reduced-motion: reduce)'

export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() =>
    typeof window === 'undefined' || typeof window.matchMedia !== 'function'
      ? false
      : window.matchMedia(query).matches,
  )

  useEffect(() => {
    if (typeof window.matchMedia !== 'function') return
    const media = window.matchMedia(query)
    const update = () => setMatches(media.matches)
    update()
    media.addEventListener('change', update)
    return () => media.removeEventListener('change', update)
  }, [query])

  return matches
}
