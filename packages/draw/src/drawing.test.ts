import { describe, expect, it } from 'vitest'
import { toneColor } from './colors'
import { drawingOf, marksOf, notesOf, readDrawing } from './drawing'
import { type Mark, newLine, newPin, newShape } from './marks'

const view = { width: 4000, height: 3000 }
const rose = toneColor('rose')
const pin: Mark = { ...newPin({ x: 0.1, y: 0.2 }), note: 'here' }
const text: Mark = { ...newPin({ x: 0.5, y: 0.5 }), kind: 'text', text: 'too dark', size: 133, color: rose }
const box: Mark = { ...newShape('rect', { x: 0.25, y: 0.5 }, { x: 0.75, y: 0.6 }, rose), lineWidth: 25, note: 'wider' }
const stroke = [
  { x: 100, y: 100 },
  { x: 400, y: 900 },
]
const line: Mark = { ...newLine(stroke, view, toneColor('blue')), lineWidth: 25 }
const drawing = drawingOf([pin, text, box, line], view)!

/** Whether the drawing with that one change is still read. */
const reads = (change: (copy: any) => void) => {
  const copy = JSON.parse(JSON.stringify(drawing))
  change(copy)
  return readDrawing(copy) !== null
}

describe('a drawing that is kept', () => {
  it('is plain JSON in the picture’s own pixels', () => {
    expect(drawing).toMatchObject({ version: 1, ...view })
    expect(drawing.marks[0]).toEqual({ id: pin.id, kind: 'pin', x: 400, y: 600, note: 'here' })
    expect(drawing.marks[2]).toMatchObject({ x: 1000, y: 1500, x2: 3000, y2: 1800, lineWidth: 25, color: 'rose' })
    expect(drawing.marks[3]).toMatchObject({ points: [100, 99.9, 400, 900], color: 'blue' })
  })

  it('comes back the same after it was stored and opened, however often', () => {
    const again = readDrawing(JSON.parse(JSON.stringify(drawing)))!
    expect(again).toEqual(drawing)
    const twice = drawingOf(marksOf(drawingOf(marksOf(again), view)!), view)
    expect(twice).toEqual(drawing)
  })

  it('is nothing without a mark, or with only a text nobody has written', () => {
    expect(drawingOf([], view)).toBeNull()
    expect(drawingOf([{ ...text, text: ' ' }], view)).toBeNull()
  })

  it('is read as it is', () => {
    expect(reads(() => {})).toBe(true)
  })

  it.each<[string, (copy: any) => void]>([
    ['a later version', (d) => (d.version = 2)],
    ['a field nobody knows', (d) => (d.crop = {})],
    ['no size', (d) => (d.width = 0)],
    ['an unknown kind', (d) => (d.marks[0].kind = 'blur')],
    ['a place left of the picture', (d) => (d.marks[0].x = -1)],
    ['a place right of it', (d) => (d.marks[0].x = 4001)],
    ['an empty text', (d) => (d.marks[1].text = '')],
    ['letters without a height', (d) => (d.marks[1].size = 0)],
    ['a colour that is CSS', (d) => (d.marks[2].color = 'url(//x)')],
    ['half a box', (d) => delete d.marks[2].y2],
    ['no line width', (d) => (d.marks[2].lineWidth = null)],
    ['half a point', (d) => d.marks[3].points.pop()],
    ['a point outside', (d) => (d.marks[3].points[2] = 4001)],
    ['one id twice', (d) => (d.marks[1].id = d.marks[0].id)],
    ['an id that is markup', (d) => (d.marks[1].id = '"><')],
  ])('is refused with %s', (_what, change) => {
    expect(reads(change)).toBe(false)
  })

  it('is refused when it is something else', () => {
    for (const other of [null, undefined, '[]', [], {}]) expect(readDrawing(other)).toBeNull()
  })

  it('says its notes with the numbers in the picture; a text has none', () => {
    expect(notesOf(drawing)).toBe('1. pin at 400, 600: here\n2. box at 1000, 1500, size 2000 x 300: wider')
    expect(notesOf(drawingOf([text], view)!)).toBe('')
  })
})
