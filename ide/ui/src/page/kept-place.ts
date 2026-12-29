/* Where a diff was scrolled to, for the way back to its tab. */

/** Scroll positions by tab id, for as long as the tabs are open. */
export type KeptPlaces = Map<string, number>

/** How long the lines may take to be there: a diff is drawn after its pane. */
const PATIENCE_MS = 3_000
/** The person is quicker than the diff: the pane is theirs. */
const BY_HAND = ['wheel', 'pointerdown', 'touchstart', 'keydown'] as const

/** Scrolls `pane` to where `id` was left, and keeps where it is from then on.
    Returns the end of it. */
export function keepPlace(pane: HTMLElement, places: KeptPlaces, id: string): () => void {
  const wanted = places.get(id) ?? 0
  const until = performance.now() + PATIENCE_MS
  let frame: number | null = null
  // On the way back it is not the person's place yet.
  let isBack = false
  const stop = () => {
    if (frame !== null) cancelAnimationFrame(frame)
    frame = null
    isBack = true
  }
  const goBack = () => {
    // Clamped to what is drawn by now.
    pane.scrollTop = wanted
    if (Math.abs(pane.scrollTop - wanted) <= 1 || performance.now() >= until) return stop()
    frame = requestAnimationFrame(goBack)
  }
  const keep = () => {
    if (isBack) places.set(id, pane.scrollTop)
  }
  goBack()
  pane.addEventListener('scroll', keep, { passive: true })
  for (const input of BY_HAND) pane.addEventListener(input, stop, { passive: true })
  return () => {
    stop()
    pane.removeEventListener('scroll', keep)
    for (const input of BY_HAND) pane.removeEventListener(input, stop)
  }
}
