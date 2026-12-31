import { describe, expect, it } from 'vitest'
import { addMark, changeMark, clearMarks, forgetMarks, NO_MARKS, redo, removeMark, undo } from './history'
import { isWriting, type MarkKeyEvent, markKeyAction } from './keys'
import { isStray, linePoints, markBox, movedMark, newLine, newPin, newShape, placeIn } from './marks'
import { addStrokePoint, MAX_STROKE_POINTS, openStrokePath, startStroke, strokePath } from './stroke'

const view = { width: 1280, height: 720 }
const pin = newPin({ x: 0.1, y: 0.1 })
const box = newShape('rect', { x: 0.2, y: 0.2 }, { x: 0.4, y: 0.5 }, 'red')
const line = newLine(
  [
    { x: 100, y: 100 },
    { x: 200, y: 150 },
    { x: 300, y: 90 },
  ],
  view,
  'blue',
)
const ids = (history: typeof NO_MARKS) => history.marks.map((mark) => mark.id)

describe('undo and redo', () => {
  it('takes back the last mark, whatever it was, and brings each back', () => {
    const all = [pin, box, line].reduce(addMark, NO_MARKS)
    const back = undo(undo(all))
    expect(ids(back)).toEqual([pin.id])
    expect(ids(redo(back))).toEqual([pin.id, box.id])
    expect(redo(redo(back)).marks).toEqual([pin, box, line])
    expect(ids(undo(undo(undo(undo(all)))))).toEqual([])
    expect(redo(all)).toBe(all)
  })

  it('brings a mark back with its note, and with a name that came late', () => {
    const noted = changeMark(addMark(NO_MARKS, pin), pin.id, (mark) => ({ ...mark, note: 'bigger' }))
    const named = changeMark(undo(noted), pin.id, (mark) => ({ ...mark, label: 'button#buy' }))
    expect(redo(named).marks).toEqual([{ ...pin, note: 'bigger', label: 'button#buy' }])
  })

  it('takes back removing one mark and clearing them all, each in its place', () => {
    const all = [pin, box, line].reduce(addMark, NO_MARKS)
    expect(ids(undo(removeMark(all, box.id)))).toEqual([pin.id, box.id, line.id])
    const cleared = clearMarks(removeMark(all, pin.id))
    expect(cleared.marks).toEqual([])
    expect(ids(undo(cleared))).toEqual([box.id, line.id])
    expect(ids(undo(undo(cleared)))).toEqual([pin.id, box.id, line.id])
  })

  it('goes on for the marks that stay when others are gone for good', () => {
    const arrow = newShape('arrow', { x: 0, y: 0 }, { x: 0.5, y: 0.5 })
    const all = removeMark([pin, box, line, arrow].reduce(addMark, NO_MARKS), line.id)
    const left = forgetMarks(all, new Set([pin.id, box.id]))
    expect(ids(left)).toEqual([arrow.id])
    expect(ids(undo(left))).toEqual([line.id, arrow.id])
    expect(ids(undo(undo(undo(left))))).toEqual([])
    expect(ids(redo(undo(left)))).toEqual([arrow.id])
    expect(ids(redo(redo(undo(undo(undo(left))))))).toEqual([line.id, arrow.id])
  })

  it('has nothing to bring back once something new is drawn', () => {
    const next = addMark(undo(addMark(NO_MARKS, pin)), box)
    expect(ids(redo(next))).toEqual([box.id])
  })
})

describe('where a mark sits', () => {
  it('is the same spot of the picture at any size and place of the pane', () => {
    const wide = { left: 0, top: 40, width: 1280, height: 720 }
    const small = { left: 300, top: 10, width: 320, height: 180 }
    expect(placeIn(wide, 640, 220)).toEqual({ x: 0.5, y: 0.25 })
    expect(placeIn(small, 460, 55)).toEqual({ x: 0.5, y: 0.25 })
    expect(placeIn({ ...small, width: 0 }, 460, 55)).toBeNull()
  })

  it('moves as a whole and stops at the edge', () => {
    const moved = movedMark(line, 0.5, -1)
    const [from, to] = [markBox(line), markBox(moved)]
    expect(to.top).toBeCloseTo(0)
    expect(to.left - from.left).toBeCloseTo(0.5)
    expect(to.bottom - to.top).toBeCloseTo(from.bottom - from.top)
    expect(moved.points?.[0]).toBeCloseTo(moved.x)
  })

  it('drops a click that was meant as nothing', () => {
    expect(isStray(newShape('rect', { x: 0.5, y: 0.5 }, { x: 0.501, y: 0.501 }))).toBe(true)
    expect(isStray(newLine([{ x: 5, y: 5 }], view))).toBe(true)
    expect(isStray(newShape('arrow', { x: 0.5, y: 0.5 }, { x: 0.9, y: 0.5 }))).toBe(false)
    expect([pin, box, line].some(isStray)).toBe(false)
  })
})

describe('a freehand line', () => {
  it('looks the same done as it did while it was drawn', () => {
    const points = Array.from({ length: 250 }, (_, i) => ({ x: i * 3, y: 200 + ((i * 13) % 29) }))
    const geometry = startStroke(points[0]!)
    const closed = points.slice(1).flatMap((point) => addStrokePoint(geometry, point) ?? [])
    expect(closed).toHaveLength(2)
    expect([...closed, openStrokePath(geometry)].join(' ')).toBe(strokePath(points))
  })

  it('stays small however long it was drawn, with its ends where they were', () => {
    const points = Array.from({ length: 20_000 }, (_, i) => ({
      x: 640 + Math.cos(i / 40) * 600,
      y: 360 + Math.sin(i / 57) * 350,
    }))
    const long = newLine(points, view)
    expect(linePoints(long, view).length).toBeLessThanOrEqual(MAX_STROKE_POINTS)
    expect(JSON.stringify(long).length).toBeLessThan(25_000)
    const kept = linePoints(long, view)
    expect(kept[0]!.x).toBeCloseTo(points[0]!.x, 0)
    expect(kept[kept.length - 1]!.y).toBeCloseTo(points[points.length - 1]!.y, 0)
  })
})

describe('keys', () => {
  const TOOLS = { v: 'select', r: 'rect', d: 'draw' } as const
  const press = (key: string, more: Partial<MarkKeyEvent> = {}, mac = true) =>
    markKeyAction({ key, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...more }, mac, TOOLS)

  it('picks a tool, ends the mode, takes back and brings back', () => {
    expect(press('v')).toEqual({ tool: 'select' })
    expect(press('r')).toEqual({ tool: 'rect' })
    expect(press('D')).toEqual({ tool: 'draw' })
    expect(press('Escape')).toBe('end')
    expect(press('z', { metaKey: true })).toBe('undo')
    expect(press('Z', { metaKey: true, shiftKey: true })).toBe('redo')
    expect(press('z', { ctrlKey: true }, false)).toBe('undo')
    expect(press('z', { ctrlKey: true })).toBeNull()
    expect(press('z')).toBeNull()
    expect(press('r', { metaKey: true })).toBeNull()
  })

  it('goes by the letter on Latin layouts and by the key on others', () => {
    expect(press('в', { code: 'KeyD' })).toEqual({ tool: 'draw' })
    expect(press('я', { code: 'KeyZ', metaKey: true })).toBe('undo')
    // Dvorak types "e" on the D key, AZERTY "w" on the Z key.
    expect(press('e', { code: 'KeyD' })).toBeNull()
    expect(press('w', { code: 'KeyZ', metaKey: true })).toBeNull()
    expect(press('.', { code: 'KeyV' })).toBeNull()
  })

  it('leaves typing alone', () => {
    expect(press('d', { isComposing: true })).toBeNull()
    expect(press('Escape', { keyCode: 229 })).toBeNull()
    expect(isWriting({ tagName: 'INPUT' })).toBe(true)
    expect(isWriting({ tagName: 'DIV', isContentEditable: true })).toBe(true)
    expect(isWriting({ tagName: 'BUTTON', isContentEditable: false })).toBe(false)
  })
})
