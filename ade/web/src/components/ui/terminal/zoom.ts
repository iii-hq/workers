/* From T3 Code's apps/web/src/terminal/ghostty/host.ts (PROVENANCE.md). */

/** Chromium's page zoom levels, with 1 first so it wins when the window size
    says nothing. */
const BROWSER_ZOOM_LEVELS = [
  1,
  0.25,
  1 / 3,
  0.5,
  2 / 3,
  0.75,
  0.8,
  0.9,
  1.1,
  1.25,
  1.5,
  1.75,
  2,
  2.5,
  3,
  4,
  5,
]

/**
 * The page's zoom, which Chromium scales wheel deltas by: without it one notch
 * counts as several rows in a program that reads the mouse.
 *
 * A tab cannot read its zoom. devicePixelRatio is zoom times display scale,
 * usually in quarter steps, which leaves a few levels; 1 always stays, for odd
 * scales. The window's outer to inner size picks one. Browser panels only make
 * that ratio larger, so the smaller axis is closer. Firefox scales the outer
 * size too, which gives 1, and its wheelDelta ignores zoom.
 */
export function browserZoomFactor(): number {
  const { devicePixelRatio, innerHeight, innerWidth, outerHeight, outerWidth } =
    window
  const levels = BROWSER_ZOOM_LEVELS.filter((level) => {
    const quarters = (devicePixelRatio / level) * 4
    return (
      level === 1 ||
      (quarters > 3.99 && Math.abs(quarters - Math.round(quarters)) < 0.01)
    )
  })
  const estimate = Math.min(outerWidth / innerWidth, outerHeight / innerHeight)
  const distance = (level: number) => Math.abs(Math.log(level / estimate))
  return levels.reduce((best, level) =>
    distance(level) < distance(best) ? level : best,
  )
}
