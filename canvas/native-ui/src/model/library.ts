/** The canvases, put together by project, by tag or by when they last changed. */

import type { BoardFile, Hue, PictureRegion } from '@iii-dev/native-ui'
import type { Canvas, Listing, Rect } from './api'
import { AGES, AGES_AGO, ageOf, type Clock, DAY } from './time'

export const BYS = ['project', 'tag', 'when'] as const
export type By = (typeof BYS)[number]

export interface Group {
  key: string
  name: string
  hue: Hue
  canvases: readonly Canvas[]
  /** How many there are of it, also the ones that weren't read. */
  count: number
}

export const NO_PROJECT = 'No project'
const NO_TAG = 'No tag'

export interface Given {
  clock: Clock | null
  now: number
  hues: ReadonlyMap<string, Hue>
  /** How many each project has, when not all of the canvases are here. */
  projects?: Listing['projects']
}

/** Every canvas is in one group: under its first tag, when it has several. The groups with the most canvases first; the ones with no name last. */
export function groupsOf(canvases: readonly Canvas[], by: By, given: Given): Group[] {
  if (by === 'when') {
    const names = given.clock ? AGES : AGES_AGO
    return names
      .map((name, age) => {
        const mine = canvases.filter((c) => ageOf(given.clock, c.updatedAt, given.now) === age)
        return { key: `when ${age}`, name, hue: 'none' as const, canvases: mine, count: mine.length }
      })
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
  const counts = new Map(by === 'project' ? given.projects?.map((p) => [p.name, p.canvases]) : [])
  return [...all]
    .map(([name, mine]) => ({
      key: `${by} ${name}`,
      name: name || (by === 'project' ? NO_PROJECT : NO_TAG),
      hue: (by === 'project' && given.hues.get(name)) || ('none' as const),
      canvases: mine,
      count: Math.max(mine.length, counts.get(name) ?? 0),
    }))
    .sort((a, b) => Number(a.key === `${by} `) - Number(b.key === `${by} `) || b.count - a.count)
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
  /** The part that is shown, from its top left, when its sides are cut: a wide screen has its name there. */
  region?: PictureRegion
}

/** The start of a screen in a frame that is narrower than it. */
const startOf = (of: { w: number; h: number }, w: number, h: number): Pick<Picture, 'region'> =>
  of.w * h > of.h * w * 1.01 ? { region: [0, 0, (w * of.h) / (h * of.w), 1] } : {}

/** Less than this of a screen says nothing. */
const LEAST = 48

/** The first screens of a canvas side by side, `height` tall, as many as go in `width`; the last is cut where the room ends. */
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
    if (pictures.length && w > left && left < LEAST) break
    const cut = Math.min(w, left)
    pictures.push({
      board: b.id,
      title: b.title,
      // As wide as it is drawn: what is cut of it is only out of sight.
      file: fileFor(b.files, w),
      w: cut,
      h: height,
      ...startOf(b, cut, height),
    })
    left -= cut + gap
  }
  return pictures
}

/** What is seen of the next one, at least, for a row to look like one that goes on. */
const PEEK = 20

/**
 * How wide each thing of a row that scrolls may be, so that the window's end
 * cuts one of them: a row whose last thing is whole looks as if it ended.
 * `widths[i](most)` is how wide it is with no more than `most`.
 */
export function goesOn(
  widths: readonly ((most: number) => number)[],
  most: number,
  { start, gap, edge }: { start: number; gap: number; edge: number },
): number[] {
  let at = start
  return widths.map((width, i) => {
    const end = at + width(most)
    const less = edge - gap - PEEK - at
    const ends = i < widths.length - 1 && end > edge - gap - PEEK && end < edge + PEEK / 2 && less > 0
    const mine = ends ? less : most
    at += width(mine) + gap
    return mine
  })
}

interface Line<T> {
  from: number
  to: number
  on: T[]
}

/** The screens beside each other, from the top. */
function linesOf<T extends Rect>(boards: readonly T[]): Line<T>[] {
  const lines: Line<T>[] = []
  for (const b of [...boards].sort((a, c) => a.y - c.y)) {
    const last = lines[lines.length - 1]
    if (last && b.y < last.to) {
      last.on.push(b)
      last.to = Math.max(last.to, b.y + b.h)
    } else lines.push({ from: b.y, to: b.y + b.h, on: [b] })
  }
  return lines
}

/** The same screens with their lines in columns, when they are much larger so in `room`: one with a line for each moment would be a thread. */
export function inColumns<T extends Rect>(boards: readonly T[], gap: number, room: { w: number; h: number }): T[] {
  const lines = linesOf(boards)
  const size = (all: readonly T[]) =>
    Math.min(
      room.w / (Math.max(...all.map((b) => b.x + b.w)) - Math.min(...all.map((b) => b.x))),
      room.h / (Math.max(...all.map((b) => b.y + b.h)) - Math.min(...all.map((b) => b.y))),
    )
  let best = [...boards]
  for (let columns = 2; columns <= Math.min(4, lines.length); columns++) {
    const each = Math.ceil(lines.length / columns)
    const moved = new Map<T, T>()
    let left = 0
    for (let i = 0; i < lines.length; i += each) {
      const mine = lines.slice(i, i + each)
      const on = mine.flatMap((line) => line.on)
      const [x, y] = [Math.min(...on.map((b) => b.x)), mine[0].from - lines[0].from]
      for (const b of on) moved.set(b, { ...b, x: b.x - x + left, y: b.y - y })
      left += Math.max(...on.map((b) => b.x + b.w)) - x + gap
    }
    const now = boards.map((b) => moved.get(b) as T)
    if (size(now) > size(best) * 1.25) best = now
  }
  return best
}

/** The same screens with no more than `gap` between two lines, and between two of a line: what matters small is what they are. */
export function tight<T extends Rect>(boards: readonly T[], gap: number): T[] {
  const lines = linesOf(boards)
  const at = new Map<T, { x: number; y: number }>()
  let up = 0
  lines.forEach((line, i) => {
    if (i) up += Math.max(0, line.from - lines[i - 1].to - gap)
    let [end, left] = [Number.POSITIVE_INFINITY, 0]
    for (const b of line.on.sort((a, c) => a.x - c.x)) {
      left += Math.max(0, b.x - end - gap)
      end = Math.max(end === Number.POSITIVE_INFINITY ? b.x : end, b.x + b.w)
      at.set(b, { x: b.x - left, y: b.y - up })
    }
  })
  return boards.map((b) => ({ ...b, ...at.get(b) }))
}

/** The top left of a screen in a frame of its own size. */
export const thumb = (
  of: { id: string; title: string; files: readonly BoardFile[]; w: number; h: number },
  w: number,
  h: number,
): Picture => ({
  board: of.id,
  title: of.title,
  file: fileFor(of.files, Math.max(w, (of.w * h) / of.h)),
  w,
  h,
  ...startOf(of, w, h),
})
