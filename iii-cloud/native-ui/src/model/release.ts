/** The "i" of a version as boxes: only its edge, for one that is on its way. */

import type { Rect } from './png'

/** An "i" is one of three sizes: in a line of text, in a row of its own, or as what a widget says. */
export type Size = 'small' | 'large' | 'home'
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
  home: { w: 13, h: 44, dot: 11, gap: 4 },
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
/** An "i" as tall as is wanted: whole with its dot where it went live, without it where it never did, an edge while it is open. */
export function iOf(went: 'live' | 'failed' | 'waits' | 'going', w: number, h: number): Rect[] {
  const body = { x: 0, y: w + 2, w, h: h - w - 2 }
  if (went === 'failed') return [body]
  const edge = went === 'live' ? {} : { edge: EDGE }
  return [
    { x: 0, y: 0, w, h: w, ...edge },
    { ...body, ...edge },
  ]
}
