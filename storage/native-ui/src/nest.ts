/** Pieces in a grid as rows of columns of rows: what Row and Column can draw of a layout. */
import type { Piece } from './layout'

export type Nest = { piece: number } | { across: boolean; parts: { share: number; of: Nest }[] }

type Placed = { at: number; piece: Piece }

/** The pieces that no line between two others cuts, along x (0) or y (1). */
function split(all: readonly Placed[], axis: 0 | 1): Placed[][] {
  const sorted = [...all].sort((a, b) => a.piece[axis] - b.piece[axis])
  const out: Placed[][] = []
  let end = -1
  for (const p of sorted) {
    if (p.piece[axis] >= end) out.push([])
    out[out.length - 1].push(p)
    end = Math.max(end, p.piece[axis] + p.piece[axis + 2])
  }
  return out
}

function of(all: readonly Placed[], across: boolean, turned = false): Nest {
  if (all.length === 1) return { piece: all[0].at }
  const parts = split(all, across ? 0 : 1)
  // Two ways and neither cuts it: a layout Row and Column can't draw.
  if (parts.length === 1) {
    if (turned) throw new Error('these pieces are no rows of columns')
    return of(all, !across, true)
  }
  const size = across ? 2 : 3
  return {
    across,
    parts: parts.map((group) => ({
      share:
        Math.max(...group.map((p) => p.piece[size - 2] + p.piece[size])) -
        Math.min(...group.map((p) => p.piece[size - 2])),
      of: of(group, !across),
    })),
  }
}

export const nest = (pieces: readonly Piece[]): Nest =>
  of(
    pieces.map((piece, at) => ({ at, piece })),
    true,
  )
