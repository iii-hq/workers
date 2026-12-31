/**
 * Marks on one picture: pins, boxes, arrows, freehand lines and short texts.
 * A place is a fraction of the picture (0..1 each way), so a mark sits where
 * it was drawn at any size of the pane, on any screen and in the painted
 * picture. `view` is the size the picture is measured in: its own pixels, or
 * the page pixels of a captured page. Everything here is pure.
 */

import { type Point, strokePath, thinStroke } from './stroke'

export type ShapeKind = 'rect' | 'arrow' | 'draw'
export type MarkKind = 'pin' | ShapeKind | 'text'

export interface Mark {
  id: string
  x: number
  y: number
  note: string
  /** A missing kind is a pin (sets saved long ago). */
  kind?: MarkKind
  x2?: number
  y2?: number
  /** A freehand line's points, `x, y, x, y, …`; `x`, `y` is where it starts. */
  points?: readonly number[]
  /** Any CSS colour. */
  color?: string
  /** How wide a line is, in `view` pixels. Without it, it is as wide on every
   * screen, however large the picture is shown. */
  lineWidth?: number
  /** The words of a text, and how high its letters are in `view` pixels. */
  text?: string
  size?: number
  /** What the mark is on, when the page knows. */
  label?: string
}

export interface Size {
  width: number
  height: number
}

export interface Box {
  left: number
  top: number
  right: number
  bottom: number
}

export const clamp = (value: number, min = 0, max = 1) => Math.min(Math.max(value, min), Math.max(min, max))

export const markKind = (mark: Mark): MarkKind => mark.kind ?? 'pin'

function newMarkId(): string {
  return `a-${Math.random().toString(36).slice(2, 10)}`
}

/** Without a kind, which is a pin. */
export function newPin(at: Point): Mark & { kind?: undefined } {
  return { id: newMarkId(), x: clamp(at.x), y: clamp(at.y), note: '' }
}

/** A finished box, arrow or line. */
export type ShapeMark = Mark & { kind: ShapeKind }

export function newShape(kind: 'rect' | 'arrow', from: Point, to: Point, color?: string): ShapeMark {
  return {
    ...newPin(from),
    kind,
    x2: clamp(to.x),
    y2: clamp(to.y),
    ...(color ? { color } : {}),
  }
}

/** A text without words yet, its first line at the pointer's height. */
export function newText(at: Point, view: Size, size: number, color?: string): Mark {
  return {
    ...newPin({ x: at.x, y: at.y - (size * 0.6) / view.height }),
    kind: 'text',
    text: '',
    size,
    ...(color ? { color } : {}),
  }
}

/** Four decimals are a tenth of a pixel on a wide screen. */
const short = (value: number) => Math.round(clamp(value) * 10_000) / 10_000

/** A freehand line from points in the view's pixels. */
export function newLine(points: readonly Point[], view: Size, color?: string): ShapeMark {
  const flat = thinStroke(points).flatMap((p) => [short(p.x / view.width), short(p.y / view.height)])
  return {
    ...newPin({ x: flat[0] ?? 0, y: flat[1] ?? 0 }),
    kind: 'draw',
    points: flat,
    ...(color ? { color } : {}),
  }
}

export function linePoints(mark: Mark, view: Size): Point[] {
  const flat = mark.points ?? []
  const points: Point[] = []
  for (let i = 0; i + 1 < flat.length; i += 2) {
    points.push({ x: flat[i]! * view.width, y: flat[i + 1]! * view.height })
  }
  return points
}

/** The line a box, an arrow or a freehand line is made of, as an SVG path. */
export function outlinePath(mark: Mark, view: Size): string {
  if (markKind(mark) === 'draw') return strokePath(linePoints(mark, view))
  const [x, y] = [mark.x * view.width, mark.y * view.height]
  const [x2, y2] = [(mark.x2 ?? mark.x) * view.width, (mark.y2 ?? mark.y) * view.height]
  return markKind(mark) === 'rect' ? `M ${x} ${y} H ${x2} V ${y2} H ${x} Z` : `M ${x} ${y} L ${x2} ${y2}`
}

export function markBox(mark: Mark): Box {
  const xs = [mark.x, mark.x2 ?? mark.x]
  const ys = [mark.y, mark.y2 ?? mark.y]
  for (const [i, value] of (mark.points ?? []).entries()) (i % 2 === 0 ? xs : ys).push(value)
  const min = (values: number[]) => values.reduce((a, b) => Math.min(a, b))
  const max = (values: number[]) => values.reduce((a, b) => Math.max(a, b))
  return { left: min(xs), top: min(ys), right: max(xs), bottom: max(ys) }
}

/** The mark moved by that much, as far as the picture goes. `box` is what has
 * to stay on it. */
export function movedMark<M extends Mark>(mark: M, dx: number, dy: number, box: Box = markBox(mark)): M {
  const x = clamp(dx, -box.left, 1 - box.right)
  const y = clamp(dy, -box.top, 1 - box.bottom)
  return {
    ...mark,
    x: mark.x + x,
    y: mark.y + y,
    ...(mark.x2 === undefined ? {} : { x2: mark.x2 + x }),
    ...(mark.y2 === undefined ? {} : { y2: mark.y2 + y }),
    ...(mark.points ? { points: mark.points.map((value, i) => value + (i % 2 === 0 ? x : y)) } : {}),
  }
}

/** Where on the picture a pointer is, as fractions; outside it, below 0 or
 * above 1. `rect` is the picture as it is painted now, at whatever size. */
export function placeIn(
  rect: { left: number; top: number; width: number; height: number },
  clientX: number,
  clientY: number,
): Point | null {
  if (rect.width <= 0 || rect.height <= 0) return null
  return { x: (clientX - rect.left) / rect.width, y: (clientY - rect.top) / rect.height }
}

/** A box or an arrow smaller than this both ways is a stray click. */
const MIN_SHAPE_SIZE = 0.01

export function isStray(mark: Mark): boolean {
  if (markKind(mark) === 'pin') return false
  if (markKind(mark) === 'text') return !mark.text?.trim()
  if (markKind(mark) === 'draw') return (mark.points?.length ?? 0) < 4
  const box = markBox(mark)
  return box.right - box.left < MIN_SHAPE_SIZE && box.bottom - box.top < MIN_SHAPE_SIZE
}

/** Each mark with its number. A text has none: it says itself what it says.
 * One that `wears` says no to has none to show, and the others keep theirs, so
 * a number always means the same mark. */
export function numbered<M extends Mark>(
  marks: readonly M[],
  wears: (mark: M) => boolean = () => true,
): { mark: M; number: number | null }[] {
  let last = 0
  return marks.map((mark) => {
    if (markKind(mark) === 'text') return { mark, number: null }
    last += 1
    return { mark, number: wears(mark) ? last : null }
  })
}

/** Whether a mark is nothing without its number: a pin, or one with a note. */
export const needsNumber = (mark: Mark): boolean => markKind(mark) === 'pin' || mark.note.trim() !== ''

/** Where a mark is, in words: `box at 120, 80, size 300 x 200`. */
export function placeWords(mark: Mark, view: Size): string {
  const x = (value: number) => Math.round(value * view.width)
  const y = (value: number) => Math.round(value * view.height)
  const box = markBox(mark)
  const area = `${x(box.left)}, ${y(box.top)}, size ${x(box.right - box.left)} x ${y(box.bottom - box.top)}`
  switch (markKind(mark)) {
    case 'pin':
      return `pin at ${x(mark.x)}, ${y(mark.y)}`
    case 'rect':
      return `box at ${area}`
    case 'arrow':
      return `arrow from ${x(mark.x)}, ${y(mark.y)} to ${x(mark.x2 ?? mark.x)}, ${y(mark.y2 ?? mark.y)}`
    case 'draw':
      return `freehand line at ${area}`
    case 'text':
      return `text at ${x(mark.x)}, ${y(mark.y)}`
  }
}
