import { useState } from 'react'
import type { MenuContent, MenuItem } from './menu-content'

/** The highlighted row. */
interface Mark {
  /** The trigger it was made for. */
  place: string
  /**
   * What the row is, or its number where the row that stands there comes with
   * the next render; `null` = none, and Enter picks nothing.
   */
  row: string | number | null
  /** The row somebody looked at went away under these letters. */
  lost: boolean
}

function rowId(item: MenuItem): string {
  return item.id ?? item.key
}

/**
 * The highlight in a list of names. New letters start at the first row when it
 * is what was typed. A list that lands late keeps the row the person was
 * looking at, wherever it is by then; if it is gone, no other takes its Enter.
 */
function inNames(
  mark: Mark,
  { items, fit }: MenuContent,
  /** Nothing is typed yet, so the first row is as good as another. */
  bare: boolean,
): Mark {
  const first = fit === 'name' && items.length > 0 ? rowId(items[0]) : null
  const { row, lost } = mark
  if (row === null)
    return lost || first === null ? mark : { ...mark, row: first }
  if (items.some((item) => rowId(item) === row)) return mark
  // A longer list goes on at its first new row.
  const next = typeof row === 'number' && row > 0 ? items[row] : undefined
  if (next) return { ...mark, row: rowId(next) }
  // At 0 new letters start; nobody has looked at a row yet.
  if (bare || typeof row === 'number') return { ...mark, row: first }
  return { ...mark, row: null, lost: true }
}

/** The number of the highlighted row, -1 for none, and what moves it. */
export function useHighlight(
  menu: MenuContent,
  place: string,
  bare: boolean,
): [active: number, move: (row: MenuItem | number) => void] {
  const [mark, setMark] = useState<Mark>({ place, row: 0, lost: false })
  const here = mark.place === place ? mark : { place, row: 0, lost: false }
  const next = menu.fit ? inNames(here, menu, bare) : here
  if (next !== mark) setMark(next)
  const move = (row: MenuItem | number) =>
    setMark({
      place,
      row: typeof row === 'number' ? row : rowId(row),
      lost: false,
    })
  const { items } = menu
  if (typeof next.row === 'number')
    return [Math.min(next.row, items.length - 1), move]
  const at = items.findIndex((item) => rowId(item) === next.row)
  return [menu.fit ? at : Math.max(at, Math.min(0, items.length - 1)), move]
}
