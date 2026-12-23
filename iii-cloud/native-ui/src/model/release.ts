/** The "i" of a version as boxes: only its edge, for one that is on its way. */

import type { Rect } from './png'

/** An "i" is one of two sizes: in a line of text, or in a row of its own. */
export type Size = 'small' | 'large'
/** The boxes of the same "i" with an edge only, as wide and as tall as the letters are: `done` is how much of its body is there, from the ground up. */
export interface Shape {
  w: number
  h: number
  dot: number
  gap: number
}
export const BOX: Record<Size, Shape> = {
  small: { w: 7, h: 21, dot: 5, gap: 2 },
  large: { w: 10, h: 32, dot: 8, gap: 3 },
}
const EDGE = 1
export function edgeOf({ w, h, dot, gap }: Shape, done: number): Rect[] {
  const body = h - dot - gap
  const full = Math.round(Math.min(1, Math.max(0, done)) * body)
  return [
    { x: 0, y: 0, w, h: dot, edge: EDGE },
    { x: 0, y: dot + gap, w, h: body, edge: EDGE },
    ...(full ? [{ x: 0, y: h - full, w, h: full }] : []),
  ]
}
