/* A read-only table of any size: only the rows and columns on screen are in
   the page. Cells are one line each; the selected one shows its whole value
   below the table. Values are text, never markup or links. */

import { type KeyboardEvent, useCallback, useId, useLayoutEffect, useRef, useState } from 'react'
import { type CellPosition, type ColumnLayout, type DelimitedTable, moveCell } from './delimited'

/** Where the reader was, kept by the caller while the tab is open. */
export interface GridPlace {
  top?: number
  left?: number
  selected?: CellPosition | null
}

interface GridWindow {
  firstRow: number
  lastRow: number
  firstColumn: number
  lastColumn: number
}

const ROW_HEIGHT = 28
const OVERSCAN_ROWS = 10
/** A cell cannot show more than this; its whole value is below the table. */
const CELL_CHARS = 200
const VALUE_CHARS = 20_000

/** A value on one line, its line breaks marked so it is clear there is more. */
export function cellText(value: string): string {
  return value.slice(0, CELL_CHARS).replace(/\s*[\r\n]+\s*/g, ' ↵ ')
}

/** The cells to draw for a scroll position. */
export function gridWindow(
  offsets: readonly number[],
  rows: number,
  view: { top: number; left: number; width: number; height: number },
): GridWindow {
  const columns = offsets.length - 1
  const right = view.left + view.width
  let firstColumn = 0
  while (firstColumn < columns - 1 && offsets[firstColumn + 1] <= view.left) firstColumn++
  let lastColumn = firstColumn
  while (lastColumn < columns && offsets[lastColumn] < right) lastColumn++
  return {
    firstRow: Math.max(0, Math.floor(view.top / ROW_HEIGHT) - OVERSCAN_ROWS),
    lastRow: Math.min(rows, Math.ceil((view.top + view.height) / ROW_HEIGHT) + OVERSCAN_ROWS),
    firstColumn: Math.max(0, firstColumn - 1),
    lastColumn: Math.min(columns, lastColumn + 1),
  }
}

const sameWindow = (a: GridWindow, b: GridWindow) =>
  a.firstRow === b.firstRow && a.lastRow === b.lastRow && a.firstColumn === b.firstColumn && a.lastColumn === b.lastColumn

const range = (from: number, to: number) => Array.from({ length: Math.max(0, to - from) }, (_, at) => from + at)

export function DataGrid({
  label,
  table,
  layout,
  place,
}: {
  label: string
  table: DelimitedTable
  layout: ColumnLayout
  place: GridPlace
}) {
  const { rows, header, columns } = table
  const { offsets, numeric } = layout
  const id = useId()
  const scroller = useRef<HTMLDivElement>(null)
  /** Set by a selection: the next layout brings its cell into view. */
  const follow = useRef(false)
  const gutter = Math.max(48, String(rows.length).length * 8 + 24)
  const [measured, setMeasured] = useState(() => gridWindow(offsets, rows.length, { top: 0, left: 0, width: 1200, height: 600 }))
  const [chosen, setChosen] = useState<CellPosition | null>(place.selected ?? null)
  // The file may have shrunk on disk since the cell was chosen.
  const selected = chosen !== null && chosen.row < rows.length && chosen.column < columns ? chosen : null

  // So may the window have been measured on a longer or wider table.
  const shown = {
    firstRow: Math.min(measured.firstRow, rows.length),
    lastRow: Math.min(measured.lastRow, rows.length),
    firstColumn: Math.min(measured.firstColumn, columns),
    lastColumn: Math.min(measured.lastColumn, columns),
  }

  const measure = useCallback(() => {
    const el = scroller.current
    if (!el) return
    place.top = el.scrollTop
    place.left = el.scrollLeft
    const next = gridWindow(offsets, rows.length, {
      top: el.scrollTop,
      left: el.scrollLeft,
      width: el.clientWidth - gutter,
      height: el.clientHeight,
    })
    setMeasured((current) => (sameWindow(current, next) ? current : next))
  }, [offsets, rows.length, gutter, place])

  useLayoutEffect(() => {
    const el = scroller.current
    if (!el) return
    el.scrollTop = place.top ?? 0
    el.scrollLeft = place.left ?? 0
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [measure, place])

  const select = (next: CellPosition) => {
    place.selected = next
    follow.current = true
    setChosen(next)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const el = scroller.current
    if (!el || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    const page = Math.max(1, Math.floor(el.clientHeight / ROW_HEIGHT) - 2)
    const next = moveCell(event.key, selected, { rows: rows.length, columns, page })
    if (next === null) return
    event.preventDefault()
    select(next)
  }

  // After the value below the table has taken its room, which may have
  // covered the cell.
  useLayoutEffect(() => {
    const el = scroller.current
    if (!el || chosen === null || !follow.current) return
    follow.current = false
    // The sticky header and row numbers cover the scroller's top and left.
    const top = chosen.row * ROW_HEIGHT
    const bottom = top + ROW_HEIGHT * 2 - el.clientHeight
    if (top < el.scrollTop) el.scrollTop = top
    else if (bottom > el.scrollTop) el.scrollTop = bottom
    const left = offsets[chosen.column]
    const right = offsets[chosen.column + 1] + gutter - el.clientWidth
    if (left < el.scrollLeft || right - left > 0) el.scrollLeft = left
    else if (right > el.scrollLeft) el.scrollLeft = right
  }, [chosen, offsets, gutter])

  const columnName = (column: number) => cellText(header[column] ?? '').trim() || `Column ${column + 1}`
  const cellId = (row: number, column: number) => `${id}-${row}-${column}`
  const value = selected === null ? null : (rows[selected.row]?.[selected.column] ?? '')
  const drawn =
    selected !== null &&
    selected.row >= shown.firstRow &&
    selected.row < shown.lastRow &&
    selected.column >= shown.firstColumn &&
    selected.column < shown.lastColumn
  const visibleColumns = range(shown.firstColumn, shown.lastColumn)
  const at = (column: number) => ({ left: gutter + offsets[column], width: offsets[column + 1] - offsets[column] })

  return (
    <>
      <div className="shui-grid-frame">
        <div
          ref={scroller}
          className="shui-grid"
          role="grid"
          aria-label={label}
          aria-readonly="true"
          aria-rowcount={rows.length + 1}
          aria-colcount={columns + 1}
          aria-activedescendant={drawn ? cellId(selected.row, selected.column) : undefined}
          tabIndex={0}
          onScroll={measure}
          onKeyDown={onKeyDown}
          onCopy={(event) => {
            // Selected text copies as usual; without any, the selected cell does.
            if (value === null || !(event.currentTarget.ownerDocument.getSelection()?.isCollapsed ?? true)) return
            event.preventDefault()
            event.clipboardData.setData('text/plain', value)
          }}
        >
          <div
            className="shui-grid-space"
            role="presentation"
            style={{ width: gutter + offsets[columns], height: (rows.length + 1) * ROW_HEIGHT }}
          >
            <div className="shui-grid-head" role="row" aria-rowindex={1} style={{ height: ROW_HEIGHT }}>
              <span className="shui-grid-gutter" role="columnheader" aria-colindex={1} aria-label="Row" style={{ width: gutter }} />
              {visibleColumns.map((column) => (
                <span
                  key={column}
                  className="shui-grid-cell"
                  role="columnheader"
                  aria-colindex={column + 2}
                  data-numeric={numeric[column] || undefined}
                  title={columnName(column)}
                  style={at(column)}
                >
                  {columnName(column)}
                </span>
              ))}
            </div>
            {range(shown.firstRow, shown.lastRow).map((row) => (
              <div
                key={row}
                className="shui-grid-row"
                role="row"
                aria-rowindex={row + 2}
                style={{ height: ROW_HEIGHT, transform: `translateY(${(row + 1) * ROW_HEIGHT}px)` }}
              >
                <span className="shui-grid-gutter" role="rowheader" aria-colindex={1} style={{ width: gutter }}>
                  {row + 1}
                </span>
                {visibleColumns.map((column) => (
                  // biome-ignore lint/a11y/useKeyWithClickEvents: the grid's arrow keys select cells
                  // biome-ignore lint/a11y/useFocusableInteractive: the grid holds the focus (aria-activedescendant)
                  <span
                    key={column}
                    id={cellId(row, column)}
                    className="shui-grid-cell"
                    role="gridcell"
                    aria-colindex={column + 2}
                    aria-selected={selected?.row === row && selected.column === column}
                    data-numeric={numeric[column] || undefined}
                    style={at(column)}
                    onClick={() => select({ row, column })}
                  >
                    {cellText(rows[row][column] ?? '')}
                  </span>
                ))}
              </div>
            ))}
          </div>
        </div>
      </div>
      {selected !== null && value !== null ? (
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a long value scrolls, and not every browser lets the keyboard in by itself
        <section className="shui-grid-value" aria-label="Selected cell" tabIndex={0}>
          <span className="shui-grid-value-name">
            {columnName(selected.column)}, row {(selected.row + 1).toLocaleString()}
          </span>
          {value === '' ? (
            <span className="shui-grid-value-name">Empty</span>
          ) : (
            <pre className="shui-grid-value-text">{value.slice(0, VALUE_CHARS)}</pre>
          )}
          {value.length <= VALUE_CHARS ? null : (
            <span className="shui-grid-value-name">
              These are the first {VALUE_CHARS.toLocaleString()} of {value.length.toLocaleString()} characters. The rest is only in the source.
            </span>
          )}
        </section>
      ) : null}
    </>
  )
}
