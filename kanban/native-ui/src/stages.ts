/**
 * What each column of a board stands for: five stages, whatever the columns
 * are called, and the small block that draws one. Pure: no `iii`.
 */

import type { Hue } from '@iii-dev/native-ui'
import type { Column } from './api'
import { last } from './format'

export type Stage = 'todo' | 'doing' | 'review' | 'done' | 'canceled'

const STAGES: readonly string[] = ['todo', 'doing', 'review', 'done', 'canceled']

/** The columns of a board and the two that close a ticket. */
export interface Board {
  columns: readonly Column[]
  done: string
  canceled: string | null
}

/**
 * Column id → stage. The configuration's word wins; without one, the first
 * column and one called `todo` are to do, the last before done is review when
 * two or more stand between (or when it is called that), the rest is doing.
 */
export function stagesOf(board: Board): Map<string, Stage> {
  const out = new Map<string, Stage>()
  const open = board.columns.filter((c) => c.id !== board.done && c.id !== board.canceled)
  const todo = (c: Column, i: number) => i === 0 || c.id === 'todo'
  const under = open.filter((c, i) => !todo(c, i))
  for (const c of board.columns) {
    const i = open.indexOf(c)
    if (c.stage && STAGES.includes(c.stage)) out.set(c.id, c.stage as Stage)
    else if (c.id === board.done) out.set(c.id, 'done')
    else if (c.id === board.canceled) out.set(c.id, 'canceled')
    else if (todo(c, i)) out.set(c.id, 'todo')
    else if (c.id === 'in_review' || c.id === 'review' || (under.length > 1 && c === last(under)))
      out.set(c.id, 'review')
    else out.set(c.id, 'doing')
  }
  return out
}

export const isOpen = (stage: Stage | undefined) => stage !== 'done' && stage !== 'canceled'

/**
 * The columns that stand aside, so that the work has the room: what was
 * canceled, and each to-do column with another after it (a backlog).
 */
export function asideOf(board: Board): string[] {
  const stages = stagesOf(board)
  const next = last(board.columns.filter((c) => stages.get(c.id) === 'todo'))?.id
  return board.columns
    .filter((c) => stages.get(c.id) === 'canceled' || (stages.get(c.id) === 'todo' && c.id !== next))
    .map((c) => c.id)
}

export interface Block {
  state: 'done' | 'doing' | 'todo' | 'past'
  hue?: Hue
}

/** A stage's block. Review has no look of its own in catalogue 7: it is drawn as what is behind, in the ink. */
export function blockOf(stage: Stage | undefined, hue: Hue): Block[] {
  const own = hue === 'none' ? {} : { hue }
  switch (stage) {
    case 'done':
      return [{ state: 'done', ...own }]
    case 'doing':
      return [{ state: 'doing', ...own }]
    case 'review':
      return [{ state: 'past' }]
    default:
      return [{ state: 'todo' }]
  }
}

/** A project's colour as a block; one without a colour is grey. */
export const squareOf = (hue: Hue): Block[] => (hue === 'none' ? [{ state: 'past' }] : [{ state: 'done', hue }])
