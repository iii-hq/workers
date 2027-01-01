import { describe, expect, it } from 'vitest'
import { TONE_NAMES, toneColor } from './colors'
import { drawingOf, readDrawing } from './drawing'
import { redo, removeMark, undo } from './history'
import { newPin, newShape } from './marks'
import {
  closeOpen,
  editMark,
  openMark,
  putMark,
  putShape,
  putText,
  type Session,
  shiftMark,
  startSession,
  step,
} from './session'

const view = { width: 1000, height: 500 }
const middle = { x: 0.5, y: 0.5 }
const empty = startSession(view, null)
const write = (session: Session, text: string) => editMark(session, session.open!.id, (mark) => ({ ...mark, text }))
const written = (text: string) => closeOpen(write(putText(empty, middle, 'red'), text))
const texts = (session: Session) => session.history.marks.map((mark) => mark.text)
const ids = (session: Session) => session.history.marks.map((mark) => mark.id)

describe('a text', () => {
  it('begun and left without words was never there', () => {
    expect(closeOpen(putText(empty, middle, 'red')).history).toEqual(empty.history)
  })

  it('given up with undo takes nothing else along', () => {
    expect(texts(step(putText(written('first'), middle, 'red'), undo))).toEqual(['first'])
  })

  it('emptied is removed, and undo brings its words back', () => {
    const one = written('too dark')
    const emptied = closeOpen(write(openMark(one, ids(one)[0]!), ' '))
    expect(texts(emptied)).toEqual([])
    expect(texts(step(emptied, undo))).toEqual(['too dark'])
  })

  it('emptied in its field comes back with one undo', () => {
    const one = written('too dark')
    const emptied = write(openMark(one, ids(one)[0]!), '')
    expect(texts(step(emptied, undo))).toEqual(['too dark'])
  })

  it('goes and comes with undo and redo', () => {
    const back = step(written('too dark'), undo)
    expect(texts(back)).toEqual([])
    expect(texts(step(back, redo))).toEqual(['too dark'])
  })
})

describe('marks from an earlier time', () => {
  const pin = newPin({ x: 0.1, y: 0.1 })
  const box = newShape('rect', { x: 0.2, y: 0.2 }, { x: 0.4, y: 0.4 })
  const again = startSession(view, drawingOf([pin, box], view))

  it('are there again, and are taken back one by one', () => {
    expect(ids(again)).toEqual([pin.id, box.id])
    expect(ids(step(again, undo))).toEqual([pin.id])
    expect(ids(step(step(again, undo), undo))).toEqual([])
    expect(ids(step(step(again, undo), redo))).toEqual([pin.id, box.id])
  })

  it('close when they are removed', () => {
    const gone = step(openMark(again, pin.id), (history) => removeMark(history, pin.id))
    expect(gone.open).toBeNull()
    expect(ids(gone)).toEqual([box.id])
  })
})

it('asks for a note after a pin or a box, not after a line', () => {
  expect(putMark(empty, newPin(middle)).open).not.toBeNull()
  expect(putShape(empty, newShape('rect', { x: 0, y: 0 }, middle)).open).not.toBeNull()
  expect(putShape(empty, { ...newPin(middle), kind: 'draw', points: [0, 0, 1, 1] }).open).toBeNull()
  expect(putShape(empty, newShape('rect', { x: 0, y: 0 }, middle), false).open).toBeNull()
})

it('gives out only what can be read again, whatever is done', () => {
  let seed = 3
  const random = () => {
    seed = (seed * 16_807) % 2_147_483_647
    return seed / 2_147_483_647
  }
  const one = <T>(of: readonly T[]): T => of[Math.floor(random() * of.length)]!
  const place = () => ({ x: random() * 1.4 - 0.2, y: random() * 1.4 - 0.2 })
  const pieces = ['x', ' ', 'dark ', '👨‍👩‍👧‍👦', 'e\u0301', 'ที่', '\ud83d', '\n']
  const words = () => Array.from({ length: Math.floor(random() * 260) }, () => one(pieces)).join('')
  const acts: ((session: Session) => Session)[] = [
    (s) => putText(s, place(), toneColor(one(TONE_NAMES))),
    (s) => putShape(s, newShape(one(['rect', 'arrow'] as const), place(), place()), random() > 0.5),
    (s) => putMark(s, newPin(place())),
    (s) => (s.open ? editMark(s, s.open.id, (mark) => ({ ...mark, text: words(), note: words() })) : s),
    (s) => (s.history.marks.length > 0 ? openMark(s, one(s.history.marks).id) : s),
    (s) => (s.history.marks.length > 0 ? shiftMark(s, one(s.history.marks).id, random() - 0.5, random() - 0.5) : s),
    closeOpen,
    (s) => step(s, undo),
    (s) => step(s, redo),
  ]
  for (const size of [view, { width: 90, height: 2300 }]) {
    let session = startSession(size, null)
    for (let i = 0; i < 1000; i += 1) {
      // From the start now and then: a few marks at a time say as much, and faster.
      session = i % 40 === 0 ? startSession(size, null) : one(acts)(session)
      const given = drawingOf(session.history.marks, size)
      if (given) expect(readDrawing(JSON.parse(JSON.stringify(given)))).toEqual(given)
    }
  }
})
