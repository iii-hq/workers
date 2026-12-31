/**
 * The marks with what undo and redo need. Drawing a mark, removing one and
 * clearing them all can be taken back; a note, a colour or a new place belongs
 * to its mark and comes and goes with it.
 */

import type { Mark } from './marks'

interface Placed<M extends Mark> {
  mark: M
  at: number
}

/** The marks a step brought (`added`) or took away. */
interface Step<M extends Mark> {
  added: boolean
  marks: readonly Placed<M>[]
}

/** `M` is a mark with what a page adds to it (the element it is on). */
export interface MarkHistory<M extends Mark = Mark> {
  marks: readonly M[]
  done: readonly Step<M>[]
  undone: readonly Step<M>[]
}

export const NO_MARKS: MarkHistory = { marks: [], done: [], undone: [] }

function without<M extends Mark>(marks: readonly M[], placed: readonly Placed<M>[]): M[] {
  const ids = new Set(placed.map(({ mark }) => mark.id))
  return marks.filter((mark) => !ids.has(mark.id))
}

function withThem<M extends Mark>(marks: readonly M[], placed: readonly Placed<M>[]): M[] {
  const next = [...marks]
  for (const { mark, at } of placed) next.splice(at, 0, mark)
  return next
}

/** The step's marks as they are now, for whoever brings them back. */
function current<M extends Mark>(step: Step<M>, marks: readonly M[]): Step<M> {
  return {
    ...step,
    marks: step.marks.map(({ mark, at }) => ({ at, mark: marks.find((m) => m.id === mark.id) ?? mark })),
  }
}

function take<M extends Mark>(history: MarkHistory<M>, step: Step<M>): MarkHistory<M> {
  const { marks } = history
  return {
    marks: step.added ? withThem(marks, step.marks) : without(marks, step.marks),
    done: [...history.done, current(step, marks)],
    undone: [],
  }
}

export function addMark<M extends Mark>(history: MarkHistory<M>, mark: M): MarkHistory<M> {
  return take(history, { added: true, marks: [{ mark, at: history.marks.length }] })
}

export function removeMark<M extends Mark>(history: MarkHistory<M>, id: string): MarkHistory<M> {
  const at = history.marks.findIndex((mark) => mark.id === id)
  const mark = history.marks[at]
  return mark ? take(history, { added: false, marks: [{ mark, at }] }) : history
}

export function clearMarks<M extends Mark>(history: MarkHistory<M>): MarkHistory<M> {
  if (history.marks.length === 0) return history
  return take(history, { added: false, marks: history.marks.map((mark, at) => ({ mark, at })) })
}

export function undo<M extends Mark>(history: MarkHistory<M>): MarkHistory<M> {
  const step = history.done[history.done.length - 1]
  if (!step) return history
  const { marks } = history
  return {
    marks: step.added ? without(marks, step.marks) : withThem(marks, step.marks),
    done: history.done.slice(0, -1),
    undone: [...history.undone, current(step, marks)],
  }
}

export function redo<M extends Mark>(history: MarkHistory<M>): MarkHistory<M> {
  const step = history.undone[history.undone.length - 1]
  if (!step) return history
  return { ...take(history, step), undone: history.undone.slice(0, -1) }
}

/** Change a mark wherever it is: what an element is called may arrive after
 * its mark was taken back. */
export function changeMark<M extends Mark>(
  history: MarkHistory<M>,
  id: string,
  change: (mark: M) => M,
): MarkHistory<M> {
  const one = (mark: M) => (mark.id === id ? change(mark) : mark)
  const steps = (list: readonly Step<M>[]) =>
    list.map((step) => ({ ...step, marks: step.marks.map((placed) => ({ ...placed, mark: one(placed.mark) })) }))
  return { marks: history.marks.map(one), done: steps(history.done), undone: steps(history.undone) }
}

/** Those marks are gone for good (they were sent): no step brings them back.
 * The steps of the others stay. */
export function forgetMarks<M extends Mark>(history: MarkHistory<M>, ids: ReadonlySet<string>): MarkHistory<M> {
  const at = history.marks.flatMap((mark, i) => (ids.has(mark.id) ? [i] : []))
  const steps = (list: readonly Step<M>[]) =>
    list
      .map((step) => ({
        ...step,
        marks: step.marks
          .filter(({ mark }) => !ids.has(mark.id))
          .map((placed) => ({ ...placed, at: placed.at - at.filter((i) => i < placed.at).length })),
      }))
      .filter((step) => step.marks.length > 0)
  return {
    marks: history.marks.filter((mark) => !ids.has(mark.id)),
    done: steps(history.done),
    undone: steps(history.undone),
  }
}
