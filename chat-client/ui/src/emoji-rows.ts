/** The emoji of a picker in rows, so that only those near the eye are drawn: 1,800 buttons make a page slow. */

import type { Emoji, Known } from './emoji'

export const TITLE = 28
/** Rows over and under what is seen that are there already. */
const AHEAD = 3

export interface Row {
  key: string
  top: number
  height: number
  /** A line with the name of the group that begins here. */
  title?: string
  emoji: readonly Emoji[]
  /** The place of its first one among all that are shown. */
  first: number
}

/** `size`: how wide and high one is. */
export function inRows(groups: Known['groups'], columns: number, size: number): Row[] {
  const rows: Row[] = []
  let top = 0
  let first = 0
  for (const { name, emoji } of groups) {
    if (name) {
      rows.push({ key: name, top, height: TITLE, title: name, emoji: [], first })
      top += TITLE
    }
    for (let at = 0; at < emoji.length; at += columns) {
      const row = emoji.slice(at, at + columns)
      rows.push({ key: `${name} ${at}`, top, height: size, emoji: row, first })
      top += size
      first += row.length
    }
  }
  return rows
}

export const heightOf = (rows: readonly Row[]) => {
  const last = rows[rows.length - 1]
  return last ? last.top + last.height : 0
}

/** The group that is seen at the top. */
export function groupAt(rows: readonly Row[], top: number): Row | undefined {
  const titles = rows.filter((row) => row.title)
  return titles.filter((row) => row.top <= top + 1).at(-1) ?? titles[0]
}

export const rowWith = (rows: readonly Row[], at: number) =>
  rows.findIndex((row) => at >= row.first && at < row.first + row.emoji.length)

/** The rows to draw while so much of them is seen, and the one with the focus wherever it is. */
export function near(rows: readonly Row[], from: number, height: number, size: number, focused: number): Row[] {
  const kept = rowWith(rows, focused)
  return rows.filter(
    (row, i) => i === kept || (row.top + row.height > from - AHEAD * size && row.top < from + height + AHEAD * size),
  )
}

/** Where an arrow leads from an emoji: up and down in its column, also over the line between two groups. */
export function step(rows: readonly Row[], at: number, key: string): number | null {
  const here = rowWith(rows, at)
  if (here < 0) return null
  const last = rows.reduce((sum, row) => sum + row.emoji.length, 0) - 1
  if (key === 'ArrowRight') return Math.min(at + 1, last)
  if (key === 'ArrowLeft') return Math.max(at - 1, 0)
  if (key === 'Home') return rows[here].first
  if (key === 'End') return rows[here].first + rows[here].emoji.length - 1
  if (key !== 'ArrowDown' && key !== 'ArrowUp') return null
  const by = key === 'ArrowDown' ? 1 : -1
  let next = here + by
  while (rows[next] && rows[next].emoji.length === 0) next += by
  const row = rows[next]
  return row ? row.first + Math.min(at - rows[here].first, row.emoji.length - 1) : null
}
