/**
 * What an environment has, built of bricks one on the other: solid for what
 * is there, an edge for what would come, amber stripes where something is
 * missing. A brick is in the ink; the edges and the stripes are pictures of
 * its size (ui/ink.tsx).
 */

import type { Tone } from '@iii-dev/native-ui'
import type { Rect } from '../model/png'
import { Boxes, Ink, letterOf } from './ink'

/** A row's height by the room it has. */
export const ROW = { tall: 56, low: 48 } as const
export type RowHeight = (typeof ROW)[keyof typeof ROW]
/** How much of it a brick covers, as a letter or a picture: what is left parts one commit from the next. */
const inkOf = (h: RowHeight) => Math.round(h * 0.82)
/** `n` letters side by side are one wider brick. */
const wide = (h: RowHeight, n = 1) => n * letterOf(inkOf(h)).w
/** How many stand in so much room: one at least, and no wider than a hand. */
export const bricksIn = (h: RowHeight, room: number) => Math.max(1, Math.min(8, Math.floor(room / wide(h))))

export const Brick = (props: { h: RowHeight; n?: number; tone?: Tone; label: string | null }) => (
  <Ink of={'b'.repeat(props.n ?? 1)} size={letterOf(inkOf(props.h)).size} tone={props.tone} label={props.label} />
)

const LINE = 1.5
interface Edge {
  h: RowHeight
  n?: number
  label?: string
  testTag?: string
  onPress?: () => void
}
export const Shell = (props: Edge) => (
  <Boxes
    onPress={props.onPress}
    testTag={props.testTag}
    label={props.label}
    color="grey"
    width={wide(props.h, props.n)}
    height={inkOf(props.h)}
    of={[{ x: 0, y: 0, w: wide(props.h, props.n), h: inkOf(props.h), edge: LINE }]}
  />
)

const [STEP, STRIPE, EVERY] = [2 / 3, 5, 11]
/** Stripes that climb to the right, step by step, inside an edge. */
export function stripes(w: number, h: number): Rect[] {
  const all: Rect[] = [{ x: 0, y: 0, w, h, edge: LINE }]
  for (let y = 0; y < h; y += STEP)
    for (let x = (y % EVERY) - EVERY; x < w; x += EVERY) {
      const [from, to] = [Math.max(0, w - x - STRIPE), Math.min(w, w - x)]
      if (to > from) all.push({ x: from, y, w: to - from, h: STEP })
    }
  return all
}
export const Hatch = (props: Edge) => (
  <Boxes
    onPress={props.onPress}
    testTag={props.testTag}
    label={props.label}
    color="amber"
    width={wide(props.h, props.n)}
    height={inkOf(props.h)}
    of={stripes(wide(props.h, props.n), inkOf(props.h))}
  />
)
