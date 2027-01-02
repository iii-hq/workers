import { withStacks } from './pane-stack-edits'
import { type PaneColumn, paneColumns, readStacks } from './pane-stacks'
import { minColumnFraction, type WorkspaceTab } from './workspace-tabs'

export interface RowResize {
  ids: string[]
  heights: number[]
}

export function resizeRows(
  column: PaneColumn,
  position: number,
  delta: number | 'reset',
  previous?: RowResize,
): RowResize {
  const ids = column.rows.map((row) => row.paneId)
  const heights = previous
    ? [...previous.heights]
    : column.rows.map((row) => row.height)
  if (delta === 'reset')
    return { ids, heights: heights.map(() => 1 / heights.length) }
  const above = heights[position - 1]
  const below = heights[position]
  const min = Math.min(minColumnFraction(heights.length), (above + below) / 4)
  const change = Math.max(min - above, Math.min(below - min, delta))
  heights[position - 1] += change
  heights[position] -= change
  return { ids, heights }
}

// Only apply a resize if the same rows still share the divider.
export function withRowHeights(
  tab: WorkspaceTab,
  change: RowResize,
): WorkspaceTab {
  const { ids, heights } = change
  const column = paneColumns(tab).find((c) => c.rows[0].paneId === ids[0])
  if (
    !column ||
    ids.length < 2 ||
    column.rows.length !== ids.length ||
    heights.length !== ids.length ||
    column.rows.some((r, i) => r.paneId !== ids[i]) ||
    heights.some((h) => !Number.isFinite(h) || h <= 0)
  )
    return tab
  return withStacks(
    tab,
    readStacks(tab).map((stack) =>
      stack[0].paneId === ids[0]
        ? stack.map((row, i) => ({ ...row, weight: heights[i] }))
        : stack,
    ),
  )
}
