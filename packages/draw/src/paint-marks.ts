/** Marks on a canvas: the same lines, texts and numbers as on the screen. */

import { canvasColor, tokenValue } from './colors'
import { clamp, linePoints, type Mark, markBox, markKind, type Size } from './marks'
import { strokePath } from './stroke'
import { TEXT_FAMILY, TEXT_RIM, TEXT_WEIGHT, textBlock } from './text'

export interface PaintColors {
  /** The number's disc and a mark without a colour of its own. */
  accent: string
  /** The number, and the ring that sets its disc off the picture. */
  onAccent: string
}

/** The theme's colours, so the pictures look like the marks on screen. */
export function themeColors(): PaintColors {
  return { accent: tokenValue('--color-accent', '#000000'), onAccent: tokenValue('--color-accent-fg', '#ffffff') }
}

/** The part of the view a picture shows, in the view's pixels. */
export interface Region extends Size {
  left: number
  top: number
}

/** An arrow's head beside the point it points at: how far it reaches back and
 * over it, and to each side. The first is the head on the screen. */
function headOf(mark: Mark, radius: number): { back: number; over: number; side: number } {
  if (mark.lineWidth) return { back: mark.lineWidth * 4, over: mark.lineWidth, side: mark.lineWidth * 2.5 }
  const length = Math.max(10, radius * 0.9)
  return { back: length * Math.cos(Math.PI / 6), over: 0, side: length * Math.sin(Math.PI / 6) }
}

function paintArrow(context: CanvasRenderingContext2D, mark: Mark, view: Size, radius: number) {
  const x1 = mark.x * view.width
  const y1 = mark.y * view.height
  const x2 = (mark.x2 ?? mark.x) * view.width
  const y2 = (mark.y2 ?? mark.y) * view.height
  const angle = Math.atan2(y2 - y1, x2 - x1)
  const { back, over, side } = headOf(mark, radius)
  const from = (along: number, across: number): [number, number] => [
    x2 + along * Math.cos(angle) - across * Math.sin(angle),
    y2 + along * Math.sin(angle) + across * Math.cos(angle),
  ]
  context.beginPath()
  context.moveTo(x1, y1)
  // A wide line ends inside the head, or its round end sticks out at the tip.
  const length = Math.hypot(x2 - x1, y2 - y1)
  context.lineTo(...(mark.lineWidth ? from(-Math.min(back, length), 0) : ([x2, y2] as const)))
  context.stroke()
  context.beginPath()
  context.moveTo(...from(over, 0))
  context.lineTo(...from(-back, -side))
  context.lineTo(...from(-back, side))
  context.closePath()
  context.fill()
}

function paintText(context: CanvasRenderingContext2D, mark: Mark, view: Size) {
  const { left, size, lines } = textBlock(mark, view)
  context.font = `${TEXT_WEIGHT} ${size}px ${TEXT_FAMILY}`
  context.textAlign = 'left'
  context.textBaseline = 'alphabetic'
  context.strokeStyle = 'white'
  context.lineWidth = size * TEXT_RIM
  for (const { words, baseline } of lines) context.strokeText(words, left, baseline)
  for (const { words, baseline } of lines) context.fillText(words, left, baseline)
}

function paintShape(context: CanvasRenderingContext2D, mark: Mark, view: Size, radius: number, color: string) {
  context.strokeStyle = color
  context.fillStyle = color
  context.lineWidth = mark.lineWidth ?? Math.max(3, radius / 4)
  context.lineCap = 'round'
  context.lineJoin = 'round'
  const kind = markKind(mark)
  if (kind === 'rect') {
    const box = markBox(mark)
    context.strokeRect(
      box.left * view.width,
      box.top * view.height,
      (box.right - box.left) * view.width,
      (box.bottom - box.top) * view.height,
    )
  } else if (kind === 'arrow') {
    paintArrow(context, mark, view, radius)
  } else if (kind === 'draw') {
    context.stroke(new Path2D(strokePath(linePoints(mark, view))))
  } else if (kind === 'text') {
    paintText(context, mark, view)
  }
}

/** The mark's number, all of it inside the region even at the very edge. */
function paintNumber(
  context: CanvasRenderingContext2D,
  mark: Mark,
  number: number,
  view: Size,
  region: Region,
  radius: number,
  colors: PaintColors,
) {
  const x = clamp(mark.x * view.width, region.left + radius, region.left + region.width - radius)
  const y = clamp(mark.y * view.height, region.top + radius, region.top + region.height - radius)
  context.beginPath()
  context.arc(x, y, radius, 0, Math.PI * 2)
  context.fillStyle = colors.accent
  context.fill()
  context.lineWidth = Math.max(2, radius / 6)
  context.strokeStyle = mark.color ? canvasColor(mark.color) : colors.onAccent
  context.stroke()
  context.fillStyle = colors.onAccent
  context.font = `bold ${Math.round(radius * 1.15)}px system-ui, sans-serif`
  context.textAlign = 'center'
  context.textBaseline = 'middle'
  context.fillText(String(number), x, y + radius * 0.05)
}

/** Paint marks (each with its number, if it has one) onto a canvas that shows
 * `region`. */
export function paintMarks(
  context: CanvasRenderingContext2D,
  marks: readonly { mark: Mark; number: number | null }[],
  view: Size,
  region: Region,
  colors: PaintColors,
) {
  context.save()
  context.scale(context.canvas.width / region.width, context.canvas.height / region.height)
  context.translate(-region.left, -region.top)
  const radius = Math.max(12, Math.min(region.width, region.height) / 48)
  for (const { mark } of marks) {
    paintShape(context, mark, view, radius, mark.color ? canvasColor(mark.color) : colors.accent)
  }
  for (const { mark, number } of marks) {
    if (number !== null) paintNumber(context, mark, number, view, region, radius, colors)
  }
  context.restore()
}
