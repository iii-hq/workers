import type { CSSProperties } from 'react'
import { type PaneColumn, type PaneRow, paneColumns } from '@/lib/pane-stacks'
import type { WorkspaceTab } from '@/lib/workspace-tabs'
import './pane-grid.css'

interface GridCell {
  column: number
  position: number
  row: PaneRow
  track: PaneColumn
  style?: CSSProperties
  divider?: boolean
}

const gutter = 6

/** Keep the keyed panel sections under the same parent in both layouts.
 * Rows share one grid track so adjacent columns can have unrelated heights. */
export function paneGrid(
  tab: WorkspaceTab,
  singleColumn: boolean,
  sizes?: number[],
) {
  const columns = paneColumns(tab, sizes)
  const stacked = !singleColumn && columns.some((c) => c.rows.length > 1)
  const cells: GridCell[] = []
  let minHeight = 0
  columns.forEach((track, column) => {
    const gaps = (track.rows.length - 1) * gutter
    track.rows.forEach((row, position) => {
      const cell: GridCell = { column, position, row, track }
      if (stacked) {
        minHeight = Math.max(minHeight, 96 / Math.max(0.01, row.height) + gaps)
        cell.style = {
          '--pane-track': column * 2 + 1,
          '--row-top': row.top,
          '--row-height': row.height,
          '--row-offset': `${position * gutter}px`,
          '--row-gaps': `${gaps}px`,
        } as CSSProperties
        cell.divider = column > 0 && position === 0
      }
      cells.push(cell)
    })
  })
  return {
    stacked,
    columns,
    cells,
    order: cells.map((c) => c.row.index),
    style: stacked
      ? {
          '--pane-tracks': columns
            .map((c) => `minmax(17.5rem, ${c.width * 1000}fr)`)
            .join(` ${gutter}px `),
          '--pane-min-height': `${minHeight}px`,
        }
      : undefined,
  }
}

export const previewArea = {
  into: 'inset-0',
  left: 'inset-y-0 left-0 w-1/2',
  right: 'inset-y-0 right-0 w-1/2',
  above: 'inset-x-0 top-0 h-1/2',
  below: 'inset-x-0 bottom-0 h-1/2',
}
