/** What a person does to a drawing while it is open. Everything here is pure. */

import { type Drawing, marksOf } from './drawing'
import { addMark, changeMark, forgetMarks, type MarkHistory, NO_MARKS, removeMark, undo } from './history'
import { isStray, type Mark, markKind, movedMark, newText, type ShapeMark, type Size } from './marks'
import type { Point } from './stroke'
import { boxOf, settledText, textSize } from './text'

export interface Session {
  view: Size
  history: MarkHistory
  /** The mark whose words are being written, as it was before. */
  open: Mark | null
}

/** Undo goes back through the marks of an earlier time as well. */
export function startSession(view: Size, drawing: Drawing | null): Session {
  const marks = drawing ? marksOf(drawing) : []
  return { view, history: marks.reduce<MarkHistory>((history, mark) => addMark(history, mark), NO_MARKS), open: null }
}

/** Done with the open mark. A new text without words was never there; one
 * whose words were all taken out is removed, and undo brings them back. */
export function closeOpen(session: Session): Session {
  const { view, history, open } = session
  if (!open) return session
  const now = history.marks.find((mark) => mark.id === open.id)
  if (!now || markKind(now) !== 'text') return { ...session, open: null }
  if (!isStray(now)) {
    return { ...session, open: null, history: changeMark(history, now.id, (mark) => settledText(mark, view)) }
  }
  const left = isStray(open)
    ? forgetMarks(history, new Set([now.id]))
    : removeMark(
        changeMark(history, now.id, () => open),
        now.id,
      )
  return { ...session, open: null, history: left }
}

export function openMark(session: Session, id: string | null): Session {
  const closed = closeOpen(session)
  return { ...closed, open: closed.history.marks.find((mark) => mark.id === id) ?? null }
}

/** A new pin or text, open for its words. */
export function putMark(session: Session, mark: Mark): Session {
  const closed = closeOpen(session)
  return openMark({ ...closed, history: addMark(closed.history, mark) }, mark.id)
}

export function putText(session: Session, at: Point, color: string): Session {
  return putMark(session, newText(at, session.view, textSize(session.view), color))
}

/** With `notes` a box or an arrow asks for its note at once; lines often come
 * in twos and threes, so theirs opens from the number. */
export function putShape(session: Session, mark: ShapeMark, notes = true): Session {
  const put = putMark(session, mark)
  return notes && mark.kind !== 'draw' ? put : { ...put, open: null }
}

export function editMark(session: Session, id: string, change: (mark: Mark) => Mark): Session {
  return { ...session, history: changeMark(session.history, id, change) }
}

export function shiftMark(session: Session, id: string, dx: number, dy: number): Session {
  return editMark(session, id, (mark) => movedMark(mark, dx, dy, boxOf(mark, session.view)))
}

/** Undo, redo or a removal, which may take the open mark away. */
export function step(session: Session, change: (history: MarkHistory) => MarkHistory): Session {
  const closed = closeOpen(session)
  // A new text that is given up takes its own step along: that was the undo.
  if (change === undo && closed.history.done.length < session.history.done.length) return closed
  return { ...closed, history: change(closed.history) }
}
