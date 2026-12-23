/** Where an open canvas is looked at first: all of it when it can be read from there, else its beginning, or what something is said about. */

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
