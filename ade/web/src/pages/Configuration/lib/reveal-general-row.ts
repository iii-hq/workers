import { hashForView } from '@/hooks/use-hash-route'

/** As long as somebody still expects the page to move. */
const MAX_WAIT_MS = 4_000
/** The id of what stands there while the General settings load. */
export const GENERAL_LOADING = 'settings-general-loading'
/** Only the row that was asked for last is waited for. */
let latest = 0

/**
 * Scroll a General row into view and flash it, once it is mounted (the page
 * may still be loading or transitioning in). The first id that exists wins, so
 * a hidden row falls back to its neighbour. The time the settings take to load
 * doesn't count.
 */
export function revealGeneralRow(anchors: string[]) {
  if (anchors.length === 0 || typeof window === 'undefined') return
  const reduceMotion = window.matchMedia?.(
    '(prefers-reduced-motion: reduce)',
  ).matches
  let start = performance.now()
  const mine = ++latest
  const tick = () => {
    if (mine !== latest) return
    const target = anchors
      .map((anchor) => document.getElementById(anchor))
      .find((element): element is HTMLElement => element !== null)
    if (!target) {
      if (document.getElementById(GENERAL_LOADING)) start = performance.now()
      if (performance.now() - start < MAX_WAIT_MS)
        window.requestAnimationFrame(tick)
      return
    }
    target.scrollIntoView({
      block: 'center',
      behavior: reduceMotion ? 'auto' : 'smooth',
    })
    target.setAttribute('data-search-flash', '')
    window.setTimeout(() => target.removeAttribute('data-search-flash'), 1600)
  }
  window.requestAnimationFrame(tick)
}

/**
 * Open the General settings tab and scroll to one of `anchors`: the way a
 * control elsewhere in the ADE (the composer's Auto mode gear) links to the
 * row that configures it. Settings already open just scroll.
 */
export function openGeneralSettingsRow(anchors: string[]) {
  if (typeof window === 'undefined') return
  const target = hashForView('configuration')
  if (window.location.hash !== target) window.location.hash = target
  revealGeneralRow(anchors)
}
