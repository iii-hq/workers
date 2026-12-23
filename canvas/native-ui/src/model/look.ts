/** What of an open canvas is looked at: all of it at first when it can be read from there, else its beginning, or what something is said about. */

import type { CanvasView } from '@iii-dev/native-ui'
import type { Rect } from './api'

/** The least a screen is drawn at to be read: closer on a phone, where two of them side by side are enough. */
const READ = { compact: 1 / 3, wide: 1 / 4 }
/** Room for the names over the first line, in dp. */
const OVER = 64
const BESIDE = 36

const around = (some: readonly Rect[]): Rect => {
  const [x, y] = [Math.min(...some.map((r) => r.x)), Math.min(...some.map((r) => r.y))]
  return { x, y, w: Math.max(...some.map((r) => r.x + r.w)) - x, h: Math.max(...some.map((r) => r.y + r.h)) - y }
}

/** Along one axis: everything in the middle when it goes in, else `from` kept after `before`, and never past the end. */
function place(all: [at: number, size: number], from: number, before: number, room: number): number {
  const [start, size] = all
  if (size + before * 2 <= room) return start - (room - size) / 2
  return Math.max(start - before, Math.min(from, start + size + before - room))
}

export function firstLook(
  boards: readonly Rect[],
  said: readonly Rect[],
  box: { w: number; h: number },
  compact: boolean,
): CanvasView {
  const all = around(boards)
  const least = compact ? READ.compact : READ.wide
  const whole = Math.min((box.w - BESIDE * 2) / all.w, (box.h - OVER * 2) / all.h)
  if (whole >= least) return { all: true }
  const [w, h] = [box.w / least, box.h / least]
  const on = said.length ? around(said.slice(0, 2)) : null
  return {
    x: place([all.x, all.w], on ? on.x + on.w / 2 - w / 2 : all.x - BESIDE / least, BESIDE / least, w),
    y: place([all.y, all.h], (on ?? all).y - OVER / least, OVER / least, h),
    w,
    h,
    pad: 0,
  }
}

/** The part of the world in view, in units, and how many dp one takes. */
export interface Region extends Rect {
  zoom: number
}

const meet = (a: Rect, b: Rect): boolean => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h

export const inView = <T extends Rect>(boards: readonly T[], region: Region): T[] =>
  boards.filter((b) => meet(b, region))

/** The small map of a surface, as the host draws it: its longer side, the plate around it, and its distance to the edges. */
const MAP = { side: 132, small: 96, room: 600, plate: 8, edge: 12 }

/** Whether the map lies on `board`. */
export function mapCovers(boards: readonly Rect[], region: Region, board: Rect, wide: boolean): boolean {
  if (!region.w || !boards.length) return false
  const box = { w: region.w * region.zoom, h: region.h * region.zoom }
  const all = around(boards)
  const scale = (box.w < MAP.room ? MAP.small : MAP.side) / Math.max(all.w, all.h)
  const [w, h] = [all.w * scale + MAP.plate * 2, all.h * scale + MAP.plate * 2]
  const map = { x: wide ? MAP.edge : box.w - MAP.edge - w, y: box.h - MAP.edge - h, w, h }
  const { x, y, zoom } = region
  return meet(map, { x: (board.x - x) * zoom, y: (board.y - y) * zoom, w: board.w * zoom, h: board.h * zoom })
}
