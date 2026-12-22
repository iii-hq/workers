import type { PictureRegion } from './types'

/**
 * The part of a picture around a point, for `Image` and `RemoteScreen`
 * (catalogue 6): `x` and `y` in fractions of the picture, `w` and `h` how
 * much of it to show. Near an edge the part moves inside the picture
 * instead of being cut, so it keeps its size.
 *
 *   region={regionAround(press.x / screen.width, press.y / screen.height, 0.4, 0.3)}
 */
export function regionAround(x: number, y: number, w: number, h = w): PictureRegion {
  const side = (v: number) => Math.min(1, Math.max(0.01, Number.isFinite(v) ? v : 1))
  const start = (at: number, size: number) =>
    Math.min(1 - size, Math.max(0, (Number.isFinite(at) ? at : 0.5) - size / 2))
  const [sw, sh] = [side(w), side(h)]
  return [start(x, sw), start(y, sh), sw, sh]
}
