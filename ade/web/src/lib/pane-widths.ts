import { neighborPane, type PaneColumn, paneColumns } from './pane-stacks'
import {
  minColumnFraction,
  type OpenDirection,
  tabPaneIds,
  tabSizes,
  type WorkspaceTab,
} from './workspace-tabs'

function scale(sizes: number[], column: PaneColumn, width: number) {
  for (const row of column.rows)
    sizes[row.index] =
      column.rows.length === 1
        ? width
        : sizes[row.index] * (width / column.width)
}

export function equalWidths(tab: WorkspaceTab) {
  const sizes = tabSizes(tab)
  const columns = paneColumns(tab, sizes)
  for (const column of columns) scale(sizes, column, 1 / columns.length)
  return sizes
}

/** Return flat sizes, including one share for each row of both columns. */
export function resizeWidths(
  tab: WorkspaceTab,
  current: number[],
  index: number,
  delta: number,
) {
  const columns = paneColumns(tab, current)
  const left = columns[index]
  const right = columns[index + 1]
  if (!left || !right) return current
  const min = minColumnFraction(columns.length)
  const bounded = Math.max(min - left.width, Math.min(right.width - min, delta))
  if (!bounded) return current
  const next = [...current]
  scale(next, left, left.width + bounded)
  scale(next, right, right.width - bounded)
  return next
}

/** Horizontal inserts go beside the entire stack, at its first flat
 * occurrence. A vertical insert still halves just one flat slot. */
export function splitWidths(
  tab: WorkspaceTab,
  index: number,
  side: OpenDirection,
  vertical: boolean,
) {
  const sizes = tabSizes(tab)
  const right = side === 'right'
  let neighbor = index + (right ? 1 : -1)
  let at = index
  let half = sizes[index] / 2
  if (!vertical && tab.paneStacks) {
    const ids = tabPaneIds(tab)
    const column = paneColumns(tab, sizes).find((c) =>
      c.rows.some((r) => r.index === index),
    )
    if (column) {
      const other = neighborPane(tab, ids[index], side)
      neighbor = other ? ids.indexOf(other) : -1
      at = Math.min(...column.rows.map((r) => r.index))
      half = column.width / 2
      scale(sizes, column, half)
    }
  } else sizes[index] = half
  const insertAt = at + (right ? 1 : 0)
  sizes.splice(insertAt, 0, half)
  return { sizes, insertAt, neighbor }
}
