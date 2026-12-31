/**
 * The wall as the rows of a List. The host draws only the rows near the screen, and it has nothing that places pieces of
 * different sizes: so the script cuts the layout into bands as wide as the page, each with up to five pieces. Every
 * piece belongs to a place of its band, never to its file: no file can move from one place to another.
 */
import type { HostFile, Hue, IconName } from '@iii-dev/native-ui'
import { type Latest, picture } from './api'
import { drawable, endingOf, folderOf, kindOf, look, nameOf } from './kinds'
import { type Piece, wall } from './layout'
import { grouped } from './words'

/** A piece as its template reads it. */
export interface Tile {
  on: boolean
  /** Its share of the band's width, in columns. */
  w: number
  said: string
  file: HostFile | null
  drawn: boolean
  plain: boolean
  ending: string
  name: string
  icon: IconName
  hue: Hue
  /** "+48": it stands for older ones of its folder. */
  more: string
  folds: boolean
}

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
  /** The large piece's label. */
  title: string
  where: string
  when: number | null
  /** The large piece has its buttons: a file by itself, on a wide page. */
  ways: boolean
}

const NOTHING: Tile = {
  on: false,
  w: 0,
  said: '',
  file: null,
  drawn: false,
  plain: false,
  ending: '',
  name: '',
  icon: 'file',
  hue: 'none',
  more: '',
  folds: false,
}

/** "postcards" of "postcards/kyoto.png"; "" at the bucket's root. */
export const placeIn = (key: string) => nameOf(folderOf(key) || '/').replace('(no name)', '')

function tileOf(f: Latest, w: number, large: boolean): Tile {
  const name = nameOf(f.key)
  const kind = kindOf(f.key, f.content_type)
  const drawn = drawable(f.key)
  const more = f.rest ? `+${grouped(f.rest.files)}` : ''
  return {
    on: true,
    w,
    said: `${name}, ${look(kind).word}, ${f.bucket}${f.rest ? `, and ${grouped(f.rest.files)} more in ${placeIn(f.key) || f.bucket}` : ''}`,
    file: drawn ? picture(f, large ? 1280 : 640) : null,
    drawn,
    plain: !drawn,
    ending: endingOf(name).slice(0, 5).toUpperCase() || 'FILE',
    name: f.rest ? placeIn(f.key) || f.bucket : name,
    icon: look(kind).icon,
    hue: look(kind).hue,
    more,
    folds: more !== '',
  }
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

/** `inside`: the wall of one bucket, whose large piece says its folder. */
export function bandsOf(files: readonly Latest[], wide: boolean, inside = false): Band[] {
  let at = 0
  return cut(wall(files.length, wide), wide).map((pieces, i) => {
    const kind = i ? 1 : wide ? 0 : 2
    const tiles = pieces.map((p, k) => tileOf(files[at + k], p[2], i === 0 && k === 0))
    const lead = files[at]
    const band: Band = {
      key: String(i),
      kind,
      at,
      ways: kind === 0 && !lead?.rest,
      p0: tiles[0] ?? NOTHING,
      p1: tiles[1] ?? NOTHING,
      p2: tiles[2] ?? NOTHING,
      p3: tiles[3] ?? NOTHING,
      p4: tiles[4] ?? NOTHING,
      title: i ? '' : nameOf(lead.key),
      where: i ? '' : inside ? placeIn(lead.key) || lead.bucket : lead.bucket,
      when: i ? null : Date.parse(lead.last_modified),
    }
    at += pieces.length
    return band
  })
}
