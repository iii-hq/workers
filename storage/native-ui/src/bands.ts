/**
 * The wall as the rows of a List. The host draws only the rows near the screen, and it has nothing that places pieces of
 * different sizes: so the script cuts the layout into bands as wide as the page, each with up to five pieces. Every
 * piece belongs to a place of its band, never to its file: no file can move from one place to another.
 */
import type { Latest } from './api'
import { across, type Face } from './face'
import { nameOf } from './kinds'
import { type Piece, wall } from './layout'
import { NOTHING, placeIn, type Tile, tileOf } from './tile'

export interface Band {
  key: string
  /** The template: 0 the first five on a wide page, 1 a row three high, 2 a row of one five high. */
  kind: number
  /** The place in the wall of its first piece. */
  at: number
  p0: Tile
  p1: Tile
  p2: Tile
  p3: Tile
  p4: Tile
  /** The large piece's label, and how wide its ground is. */
  title: string
  where: string
  when: number | null
  label: number
  /** The large piece has its buttons: a file by itself, on a wide page. */
  ways: boolean
}

/** The pieces of a wall by the band they are in: the first five of a wide page together, then each row. */
export function cut(pieces: readonly Piece[], wide: boolean): (readonly Piece[])[] {
  const out: Piece[][] = []
  if (wide && pieces.length) out.push(pieces.slice(0, 5))
  for (const p of pieces.slice(wide ? 5 : 0)) {
    const row = out[out.length - 1]
    if (row && row[0][1] === p[1] && !(wide && out.length === 1)) row.push(p)
    else out.push([p])
  }
  return out
}

/** How wide a label with these two lines is: 14 in at each side, and room for "23 minutes ago" when it has a time. */
export const labelWide = (title: string, below: string, size = 14, timed = true) =>
  Math.ceil(Math.max(across(title, size), across(below, 12) + (timed ? 98 : 0))) + 30

export interface View {
  wide: boolean
  /** How wide one column is, in dp. */
  column: number
  /** The wall of one bucket: its large piece says its folder. */
  inside?: boolean
  face?(f: Latest): Face | undefined
}

export function bandsOf(files: readonly Latest[], view: View): Band[] {
  let at = 0
  return cut(wall(files.length, view.wide), view.wide).map((pieces, i) => {
    const tiles = pieces.map((p, k) => {
      const f = files[at + k]
      return tileOf(f, p[2], p[2] * view.column, i === 0 && k === 0 ? 1280 : 640, view.face?.(f))
    })
    const lead = files[at]
    const kind = i ? 1 : view.wide ? 0 : 2
    const title = i ? '' : nameOf(lead.key)
    const where = i ? '' : `${view.inside ? placeIn(lead.key) || lead.bucket : lead.bucket},`
    const band: Band = {
      key: String(i),
      kind,
      at,
      ways: kind === 0 && !lead.rest,
      p0: tiles[0] ?? NOTHING,
      p1: tiles[1] ?? NOTHING,
      p2: tiles[2] ?? NOTHING,
      p3: tiles[3] ?? NOTHING,
      p4: tiles[4] ?? NOTHING,
      title,
      where,
      when: i ? null : Date.parse(lead.last_modified),
      label: i ? 0 : Math.min(labelWide(title, where), pieces[0][2] * view.column - (view.wide ? 300 : 24)),
    }
    at += pieces.length
    return band
  })
}
