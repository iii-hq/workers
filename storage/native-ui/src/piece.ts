/** A file as the app needs it to draw its face, in the wall and on a cover: what it is, and where its bytes come from. */
import type { BoardFile, FaceOver, HostFile, Hue } from '@iii-dev/native-ui'
import { type Latest, picture, whole } from './api'
import { drawable, folderOf, nameOf } from './kinds'
import { grouped } from './words'

export interface Piece {
  id: string
  name: string
  mime: string | null
  size: number
  /** Its bytes, of which the app reads as little as its kind needs; null for a picture the worker makes light copies of. */
  file: HostFile | null
  pictures: readonly BoardFile[] | null
  /** "+48": it stands for older ones of its folder. */
  over: FaceOver | null
  /** What a screen reader says of one that stands for others. */
  said: string | null
  where: string
  when: number
  /** A file by itself: it has the three buttons in the large place. */
  alone: boolean
}

export const idOf = (f: Latest) => `${f.bucket}/${f.key}`

/** "postcards" of "postcards/kyoto.png"; "" at the bucket's root. */
const placeIn = (key: string) => nameOf(folderOf(key) || '/').replace('(no name)', '')

/** How wide the light copies are: the small pieces', and the large one's. */
const COPIES = [640, 1280] as const

/** What of a file its face is made of. */
export function faceOf(f: Latest): Pick<Piece, 'name' | 'mime' | 'size' | 'file' | 'pictures' | 'over' | 'said'> {
  const light = drawable(f.key)
  const folder = placeIn(f.key) || f.bucket
  const more = f.rest ? `+${grouped(f.rest.files)}` : ''
  return {
    name: nameOf(f.key),
    mime: f.content_type ?? null,
    size: f.size,
    file: light ? null : whole(f),
    pictures: light ? COPIES.map((w) => ({ w, ...picture(f, w) })) : null,
    over: more ? { title: more, detail: folder } : null,
    said: more ? `${nameOf(f.key)}, and ${more.slice(1)} more in ${folder}` : null,
  }
}

/** `inside`: in the wall of one bucket, where the folder says more than the bucket. */
export const pieceOf = (f: Latest, inside = false): Piece => ({
  id: idOf(f),
  ...faceOf(f),
  where: `${(inside && placeIn(f.key)) || f.bucket},`,
  when: Date.parse(f.last_modified),
  alone: !f.rest,
})

const HUES = ['blue', 'purple', 'teal', 'green', 'amber', 'rose'] as const satisfies readonly Hue[]

/** A bucket's colour, from its name alone, by the rule an Avatar has: the same on every screen and every device. */
export function hueOf(name: string): Hue {
  let sum = 0
  for (let i = 0; i < name.length; i++) sum += name.charCodeAt(i)
  return HUES[sum % HUES.length]
}
