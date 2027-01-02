/** The sizes a page is played at: the one it was drawn for, the usual ones, and what lies between them. */

import type { BoardView } from './api'

export interface Size {
  w: number
  h: number
}
export interface Stop extends Size {
  label: string
}

export const STOPS: readonly Stop[] = [
  { label: 'Phone', w: 390, h: 844 },
  { label: 'Fold, open', w: 851, h: 882 },
  { label: 'Computer', w: 1440, h: 900 },
]

/** How tall a device this wide is. */
export function heightFor(w: number): number {
  const after = STOPS.findIndex((s) => s.w >= w)
  if (after < 0) return STOPS[STOPS.length - 1].h
  if (after === 0) return STOPS[0].h
  const [a, b] = [STOPS[after - 1], STOPS[after]]
  return Math.round(a.h + ((b.h - a.h) * (w - a.w)) / (b.w - a.w))
}

export const stopAt = (w: number): number => STOPS.findIndex((s) => s.w === w)

/** The tallest a device is for its width: a phone, a tablet, a computer. */
const tallest = (w: number): number => w * (w < 600 ? 2.4 : w < 1200 ? 1.5 : 0.8)

/**
 * As it was drawn. A board that is taller than any device shows its whole
 * page; played, it scrolls, as it will for who uses it.
 */
export const drawnSize = ({ w, h }: Pick<BoardView, 'w' | 'h'>): Size => ({
  w,
  h: h > tallest(w) ? heightFor(w) : h,
})

/** Rounder on a phone than on a computer. */
export const radiusFor = (w: number): number => (w < 500 ? 34 : w < 1000 ? 26 : 10)
/** Between a phone and a computer there is a fold, and it bends in the middle. */
export const bends = (w: number): boolean => w > 700 && w < 1000

/** `shown at 84%`; as large as it is, `real size`. */
export const shownAt = (scale: number): string =>
  scale > 0.995 ? 'real size' : `shown at ${Math.max(1, Math.round(scale * 100))}%`

/** The screens that can be played, those of the same part of the canvas first. */
export function playable(boards: readonly BoardView[], of: string | null): BoardView[] {
  const all = boards.filter((b) => b.live && b.page && b.state === 'ready')
  const here = boards.find((b) => b.id === of)?.section
  return here ? [...all.filter((b) => b.section === here), ...all.filter((b) => b.section !== here)] : all
}
