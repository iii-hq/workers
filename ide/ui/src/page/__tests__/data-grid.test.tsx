import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'

vi.mock('react', async (original) => {
  const { hooks } = await import('./bare-hooks')
  return {
    ...(await original<typeof import('react')>()),
    ...hooks,
    useLayoutEffect: hooks.useEffect,
    useId: () => 'grid',
  }
})

import { DataGrid } from '../DataGrid'
import { columnLayout, type DelimitedTable } from '../delimited'
import { mount } from './bare-hooks'

const props = (rows: number, columns: number) => {
  const cells = (row: number) => Array.from({ length: columns }, (_, column) => `r${row}c${column}`)
  const table: DelimitedTable = {
    moreRows: false,
    moreColumns: false,
    openQuoteLine: null,
    header: cells(0),
    rows: Array.from({ length: rows }, (_, row) => cells(row + 1)),
    columns,
  }
  return { label: 'orders.csv', table, layout: columnLayout(table), place: {} }
}

it('draws what is left when its file shrinks on disk', () => {
  const grid = mount(DataGrid, props(100, 6))
  expect(renderToStaticMarkup(grid.result)).toContain('r20c5')
  grid.rerender(props(5, 2))
  const html = renderToStaticMarkup(grid.result)
  expect(html.match(/role="rowheader"/g)).toHaveLength(5)
  expect(html).toContain('r5c1')
  expect(html).not.toContain('c2<')
  grid.rerender(props(0, 1))
  expect(renderToStaticMarkup(grid.result)).not.toContain('role="gridcell"')
})
