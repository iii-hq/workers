/**
 * A drawing as it is kept: plain JSON in the pixels of its picture, the way
 * the picture is seen (a photo turned by its EXIF data is measured turned).
 * Line widths and letter heights are in the same pixels. Whatever isn't
 * exactly this is refused.
 */

import { z } from 'zod'
import { TONE_NAMES, toneColor, toneOf } from './colors'
import { isStray, type Mark, markKind, numbered, placeWords, type Size } from './marks'
import { MAX_STROKE_POINTS } from './stroke'
import { keptText, lineWidth, MAX_TEXT, textSize } from './text'

const length = z.number().positive()
const at = z.number().nonnegative()
const id = z.string().regex(/^[\w-]{1,64}$/)
const color = z.enum(TONE_NAMES)
const place = { id, x: at, y: at }
const line = { color, lineWidth: length, note: z.string() }

const markSchema = z.discriminatedUnion('kind', [
  z.strictObject({ ...place, kind: z.literal('pin'), note: z.string() }),
  z.strictObject({ ...place, kind: z.enum(['rect', 'arrow']), x2: at, y2: at, ...line }),
  z.strictObject({
    ...place,
    kind: z.literal('draw'),
    /** `x, y, x, y, …` */
    points: z
      .array(at)
      .min(4)
      .max(MAX_STROKE_POINTS * 2)
      .refine((points) => points.length % 2 === 0),
    ...line,
  }),
  z.strictObject({
    ...place,
    kind: z.literal('text'),
    text: z
      .string()
      .max(MAX_TEXT)
      .refine((text) => text.trim() !== ''),
    size: length,
    color,
  }),
])

const drawingSchema = z
  .strictObject({
    version: z.literal(1),
    /** The picture's size in its own pixels. */
    width: z.int().positive(),
    height: z.int().positive(),
    marks: z.array(markSchema).min(1),
  })
  .refine(({ width, height, marks }) => {
    const inside = (x: number, y: number) => x <= width && y <= height
    return marks.every((mark) => {
      if (!inside(mark.x, mark.y)) return false
      if (mark.kind === 'rect' || mark.kind === 'arrow') return inside(mark.x2, mark.y2)
      return mark.kind !== 'draw' || mark.points.every((value, i) => value <= (i % 2 === 0 ? width : height))
    })
  })
  .refine(({ marks }) => new Set(marks.map((mark) => mark.id)).size === marks.length)

export type Drawing = z.infer<typeof drawingSchema>
export type DrawnMark = Drawing['marks'][number]

/** The drawing in something that was stored; null when it isn't one, or is
 * one of a version this code doesn't know. */
export function readDrawing(value: unknown): Drawing | null {
  const read = drawingSchema.safeParse(value)
  return read.success ? read.data : null
}

/** A hundredth of a pixel, so what is opened and given out again is the same. */
const pixels = (fraction: number, whole: number) =>
  Math.min(whole, Math.max(0, Math.round(fraction * whole * 100) / 100))

function drawnMark(mark: Mark, view: Size): DrawnMark {
  const x = (value: number) => pixels(value, view.width)
  const y = (value: number) => pixels(value, view.height)
  const base = { id: mark.id, x: x(mark.x), y: y(mark.y) }
  const tone = toneOf(mark.color) ?? TONE_NAMES[0]
  const kind = markKind(mark)
  if (kind === 'pin') return { ...base, kind, note: mark.note }
  if (kind === 'text') {
    return { ...base, kind, text: keptText(mark.text ?? ''), size: mark.size ?? textSize(view), color: tone }
  }
  const line = { color: tone, lineWidth: mark.lineWidth ?? lineWidth(view), note: mark.note }
  if (kind === 'draw') {
    return {
      ...base,
      kind,
      points: (mark.points ?? []).map((value, i) => (i % 2 === 0 ? x(value) : y(value))),
      ...line,
    }
  }
  return { ...base, kind, x2: x(mark.x2 ?? mark.x), y2: y(mark.y2 ?? mark.y), ...line }
}

/** The marks as they are kept; null when there is nothing to keep. */
export function drawingOf(marks: readonly Mark[], view: Size): Drawing | null {
  // A text nobody has written yet is no mark.
  const kept = marks.filter((mark) => markKind(mark) !== 'text' || !isStray(mark))
  if (kept.length === 0) return null
  return { version: 1, width: view.width, height: view.height, marks: kept.map((mark) => drawnMark(mark, view)) }
}

/** The marks to go on with. */
export function marksOf({ width, height, marks }: Drawing): Mark[] {
  return marks.map((mark): Mark => {
    const base = { id: mark.id, kind: mark.kind, x: mark.x / width, y: mark.y / height }
    if (mark.kind === 'pin') return { ...base, note: mark.note }
    if (mark.kind === 'text') {
      return { ...base, note: '', text: mark.text, size: mark.size, color: toneColor(mark.color) }
    }
    const line = { ...base, note: mark.note, color: toneColor(mark.color), lineWidth: mark.lineWidth }
    if (mark.kind === 'draw') {
      return { ...line, points: mark.points.map((value, i) => value / (i % 2 === 0 ? width : height)) }
    }
    return { ...line, x2: mark.x2 / width, y2: mark.y2 / height }
  })
}

/** The notes in words, one line each, with the numbers the painted picture
 * shows: `2. box at 120, 80, size 300 x 200: too dark`. Empty without any. */
export function notesOf(drawing: Drawing): string {
  return numbered(marksOf(drawing))
    .filter(({ mark }) => mark.note.trim())
    .map(({ mark, number }) => `${number}. ${placeWords(mark, drawing)}: ${mark.note.trim()}`)
    .join('\n')
}
