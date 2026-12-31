/** A file as a piece of a wall or of a cover reads it: every field is there, because a List's template binds them all. */
import type { HostFile } from '@iii-dev/native-ui'
import { type Latest, picture } from './api'
import { type Bar, colour, cutLines, darkInk, type Face, more, NO_BAR } from './face'
import { drawable, endingOf, folderOf, kindOf, look, nameOf } from './kinds'

export interface Tile {
  on: boolean
  /** Its share of the band's width, in columns. */
  w: number
  said: string
  /** The kind's colour, under everything else. */
  back: string
  dark: boolean
  light: boolean
  /** Its picture, over its colour. */
  file: HostFile | null
  drawn: boolean
  /** The ending, large, with the name under it. */
  big: string
  name: string
  titled: boolean
  /** What its bytes say. */
  head: string
  headed: boolean
  text: string
  worded: boolean
  code: string
  coded: boolean
  barred: boolean
  /** The rows of a table: in an item only when it has them, because a wall sends them again with every other piece. */
  b0?: Bar
  b1?: Bar
  b2?: Bar
  b3?: Bar
  b4?: Bar
  b5?: Bar
  /** "+48": it stands for older ones of its folder. */
  folds: boolean
  more: string
  folder: string
}

export const BARS = ['b0', 'b1', 'b2', 'b3', 'b4', 'b5'] as const

export const NOTHING: Tile = {
  on: false,
  w: 0,
  said: '',
  back: colour('other'),
  dark: false,
  light: false,
  file: null,
  drawn: false,
  big: '',
  name: '',
  titled: false,
  head: '',
  headed: false,
  text: '',
  worded: false,
  code: '',
  coded: false,
  barred: false,
  folds: false,
  more: '',
  folder: '',
}

/** "postcards" of "postcards/kyoto.png"; "" at the bucket's root. */
export const placeIn = (key: string) => nameOf(folderOf(key) || '/').replace('(no name)', '')

/** `px`: how wide the piece is, for the lines of a code. `edge`: how sharp its picture. */
export function tileOf(f: Latest, w: number, px: number, edge: 320 | 640 | 1280, face?: Face): Tile {
  const name = nameOf(f.key)
  const kind = kindOf(f.key, f.content_type)
  const drawn = drawable(f.key)
  const folder = placeIn(f.key) || f.bucket
  // A sound and an archive are known by their names, not by what they end in.
  const called = kind === 'audio' || kind === 'archive'
  const says = !!face && (!!face.bars || !!face.code || !!face.text || !!face.head)
  const bars = face?.bars ?? []
  return {
    ...NOTHING,
    on: true,
    w,
    said: `${name}, ${look(kind).word}, ${f.bucket}${f.rest ? `, and ${more(f.rest.files).slice(1)} more in ${folder}` : ''}`,
    back: colour(kind),
    dark: !drawn && darkInk(kind),
    light: !drawn && !darkInk(kind),
    file: drawn ? picture(f, edge) : null,
    drawn,
    big: `.${endingOf(name) || 'file'}`,
    name,
    titled: !drawn && !says && !called,
    head: called ? name : (face?.head ?? ''),
    headed: !drawn && (called || !!face?.head),
    text: face?.text ?? '',
    worded: !!face?.text,
    code: face?.code ? cutLines(face.code, Math.max(12, Math.floor((px - 28) / 6.7))) : '',
    coded: !!face?.code,
    barred: bars.length > 0,
    ...(bars.length ? Object.fromEntries(BARS.map((b, i) => [b, bars[i] ?? NO_BAR])) : {}),
    folds: !!f.rest,
    more: f.rest ? more(f.rest.files) : '',
    folder,
  }
}
