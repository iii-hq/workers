/** What a canvas has to say on Home, where one of them speaks at a time. */

import type { Canvas, Rect } from './api'
import { fileFor, type Picture } from './library'
import { type Clock, momentText } from './time'
import { count, newsTitle } from './words'

/** What a canvas is at: it asks something, something of it is done, it is drawn, its notes wait to be sent, they wait to be read, or nothing. */
export type Moment = 'asks' | 'new' | 'drawing' | 'notes' | 'waiting' | 'calm'
/** What the widget was set to show. */
export type Wanted = 'any' | 'new' | 'drawing' | 'notes'

/** What asks the person comes first; then what goes by itself and is soon over; then what stays until somebody comes. */
const ORDER: readonly Moment[] = ['asks', 'new', 'drawing', 'notes', 'waiting', 'calm']

/** Everything a canvas is at now, what matters most first. */
function moments(c: Canvas): Moment[] {
  const all: Moment[] = []
  if (c.news) all.push(c.news.questions ? 'asks' : 'new')
  if (c.open?.status === 'drawing') all.push('drawing')
  if (c.drafts) all.push('notes')
  if (c.open?.status === 'sent') all.push('waiting')
  return all.length ? all : ['calm']
}
export const momentOf = (c: Canvas): Moment => moments(c)[0]

const FITS: Record<Wanted, readonly Moment[]> = {
  any: ORDER,
  new: ['asks', 'new'],
  drawing: ['drawing', 'waiting'],
  notes: ['notes'],
}

export interface Said {
  canvas: Canvas
  moment: Moment
}

/** The canvas that speaks: of those at what matters most, the one that changed last. */
export function speaks(canvases: readonly Canvas[], wanted: Wanted): Said | null {
  let best: Said | null = null
  for (const canvas of canvases) {
    const moment = moments(canvas).find((m) => FITS[wanted].includes(m))
    if (!moment) continue
    const by = best ? ORDER.indexOf(moment) - ORDER.indexOf(best.moment) : -1
    if (by < 0 || (by === 0 && best && canvas.updatedAt > best.canvas.updatedAt)) best = { canvas, moment }
  }
  return best
}

/** Said when no canvas is at what the widget shows. */
export const SILENT: Record<Wanted, string> = {
  any: 'No canvas yet',
  new: 'Nothing new since you looked',
  drawing: 'Nothing is being drawn',
  notes: 'No notes to send',
}

/** The canvases with something for the person first, then the last ones. */
export const forHome = (canvases: readonly Canvas[]): Canvas[] =>
  [...canvases].sort(
    (a, b) => Number(momentOf(a) === 'calm') - Number(momentOf(b) === 'calm') || b.updatedAt - a.updatedAt,
  )

/** Under a canvas's name: what it waits for, else when it changed. */
export function homeLine(c: Canvas, clock: Clock | null, now: number): string {
  const moment = momentOf(c)
  if (c.news && (moment === 'asks' || moment === 'new')) return newsTitle(c.news, c.last)
  if (moment === 'drawing') return 'Drawing now'
  if (moment === 'notes') return `${count(c.drafts, 'note')} to send`
  if (moment === 'waiting') return c.open?.stuck ? 'No answer yet' : 'The agent has your notes'
  return momentText(clock, c.updatedAt, now)
}

/** The first screens of a canvas, each whole, as large as the box takes: side by side while they fit. */
export function whole(boards: Canvas['boards'], height: number, width: number, gap: number): Picture[] {
  const drawn = boards.filter((b) => b.files.length)
  const [first] = drawn
  if (!first || height <= 0 || width <= 0) return []
  const h = Math.floor(Math.min(height, (width * first.h) / first.w))
  const pictures: Picture[] = []
  let left = width
  for (const b of drawn) {
    const w = Math.floor((b.w * h) / b.h)
    if (w > left) break
    pictures.push({ board: b.id, title: b.title, file: fileFor(b.files, w), w, h })
    left -= w + gap
  }
  return pictures
}

/** A picture that fills the box, held at its top: for a screen that is taller, its bottom is cut. */
export const filling = (b: Rect, box: { w: number; h: number }): { w: number; h: number } => ({
  w: box.w,
  h: Math.floor(Math.min(box.h, (box.w * b.h) / b.w)),
})
