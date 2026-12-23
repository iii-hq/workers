/** The canvases, put together by project, by tag or by when they last changed. */

import type { BoardFile, Hue } from '@iii-dev/native-ui'
import type { Canvas, Listing, Rect } from './api'
import { AGES, AGES_AGO, ageOf, type Clock, DAY } from './time'

export const BYS = ['project', 'tag', 'when'] as const
export type By = (typeof BYS)[number]

export interface Group {
  key: string
  name: string
  hue: Hue
  canvases: readonly Canvas[]
}

export const NO_PROJECT = 'No project'
const NO_TAG = 'No tag'

export interface Given {
  clock: Clock | null
  now: number
  hues: ReadonlyMap<string, Hue>
}

/** Every canvas is in one group: under its first tag, when it has several. The groups with the most canvases first; the ones with no name last. */
export function groupsOf(canvases: readonly Canvas[], by: By, given: Given): Group[] {
  if (by === 'when') {
    const names = given.clock ? AGES : AGES_AGO
    return names
      .map((name, age) => ({
        key: `when ${age}`,
        name,
        hue: 'none' as const,
        canvases: canvases.filter((c) => ageOf(given.clock, c.updatedAt, given.now) === age),
      }))
      .filter((group) => group.canvases.length)
  }
  const nameOf = (c: Canvas): string => (by === 'project' ? c.project : c.tags[0]) ?? ''
  const all = new Map<string, Canvas[]>()
  for (const c of canvases) {
    const name = nameOf(c)
    const group = all.get(name)
    if (group) group.push(c)
    else all.set(name, [c])
  }
  return [...all]
    .map(([name, mine]) => ({
      key: `${by} ${name}`,
      name: name || (by === 'project' ? NO_PROJECT : NO_TAG),
      hue: (by === 'project' && given.hues.get(name)) || ('none' as const),
      canvases: mine,
    }))
    .sort((a, b) => Number(a.key === `${by} `) - Number(b.key === `${by} `) || b.canvases.length - a.canvases.length)
}

/** The tags, the ones on the most canvases first. */
export const tagsOf = (listing: Listing): string[] =>
  [...listing.tags].sort((a, b) => b.canvases - a.canvases || (a.name < b.name ? -1 : 1)).map((tag) => tag.name)

/** `48 canvases in 6 projects`. */
export const projectCount = (canvases: readonly Canvas[]): number =>
  new Set(canvases.flatMap((c) => (c.project ? [c.project] : []))).size

/** A month: what changed since then is shown whole, the rest is only counted. */
const RECENT = 30 * DAY
const MOST = 12

/** The canvases of a group that are drawn with their screens and their names: the ones of the last month, the first at least. */
export const recent = (canvases: readonly Canvas[], now: number): number =>
  Math.max(1, Math.min(MOST, canvases.filter((c) => now - c.updatedAt < RECENT).length))

/** The narrowest picture that is sharp `width` dp wide, or the widest there is. */
export const fileFor = (files: readonly BoardFile[], width: number): BoardFile | undefined =>
  files.find((file) => file.w >= width * 2) ?? files[files.length - 1]

export interface Picture {
  board: string
  title: string
  file: BoardFile | undefined
  w: number
  h: number
}

/** The first screens of a canvas side by side, `height` tall, as many as go in `width`: one at least, cut when it is wider. */
export function strip(
  boards: readonly (Rect & { id: string; title: string; files: readonly BoardFile[] })[],
  height: number,
  width: number,
  gap: number,
): Picture[] {
  const pictures: Picture[] = []
  let left = width
  for (const b of boards) {
    const w = Math.round((b.w * height) / b.h)
    if (pictures.length && w > left) break
    const cut = Math.min(w, width)
    pictures.push({ board: b.id, title: b.title, file: fileFor(b.files, cut), w: cut, h: height })
    left -= cut + gap
  }
  return pictures
}
