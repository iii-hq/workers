import { expect, it } from 'vitest'
import { moveStackFrame } from '@/lib/pane-stack-edits'
import { neighborPane, paneColumns, visualOrder } from '@/lib/pane-stacks'
import { withPaneTabDropped } from '@/lib/pane-tab-drop'
import { resourcePaneFor } from '@/lib/pane-tabs'
import { equalWidths, resizeWidths } from '@/lib/pane-widths'
import {
  tabSizes,
  type WorkspaceTab,
  withPaneRemoved,
  withPaneSplit,
  withScreenOpenedBeside,
} from '@/lib/workspace-tabs'
import { paneGrid } from './pane-grid'

const tab: WorkspaceTab = {
  id: 'home',
  paneIds: ['chat', 'web', 'logs'],
  screens: ['chat', 'ext:browser', 'traces'],
  sizes: [0.4, 0.2, 0.4],
  paneStacks: [
    [
      { paneId: 'logs', weight: 3 },
      { paneId: 'web', weight: 1 },
    ],
  ],
}

it('maps one track per stack, with independent row geometry and one width handle', () => {
  const desktop = paneGrid(tab, false)
  expect(desktop.stacked).toBe(true)
  expect(desktop.cells.map((cell) => cell.row.paneId)).toEqual([
    'chat',
    'logs',
    'web',
  ])
  expect(desktop.cells.filter((c) => c.divider)).toHaveLength(1)
  expect(desktop.cells[2].style).toMatchObject({
    '--row-top': 0.75,
    '--row-height': 0.25,
    '--row-offset': '6px',
  })
  const phone = paneGrid(tab, true)
  expect(phone.stacked).toBe(false)
  expect(phone.order).toEqual([0, 2, 1])
  expect(phone.cells.every((cell) => !cell.style && !cell.divider)).toBe(true)
  const flat = paneGrid({ ...tab, paneStacks: undefined }, false)
  expect(flat.stacked).toBe(false)
  expect(flat.style).toBeUndefined()
  expect(flat.order).toEqual([0, 1, 2])
})

it('resizes the whole column and retains its flat proportions', () => {
  const resized = resizeWidths(tab, tabSizes(tab), 0, 0.1)
  expect(resized[0]).toBeCloseTo(0.5)
  expect(resized[2]).toBeCloseTo(2 * resized[1])
  expect(resized[1] + resized[2]).toBeCloseTo(0.5)
  expect(equalWidths(tab)[2]).toBeCloseTo(1 / 3)
  expect(paneGrid(tab, false, resized).cells[1].row.height).toBe(0.75)
})

it('finds the actual neighbor and inserts beside a whole column', () => {
  expect(resourcePaneFor(tab)).toBe('logs')
  expect(neighborPane(tab, 'logs', 'right')).toBeUndefined()
  const next = withPaneSplit(tab, 'logs', 'left', null, () => 'extra')
  expect(paneColumns(next).map((c) => c.rows[0].paneId)).toEqual([
    'chat',
    'extra',
    'logs',
  ])
  expect(paneColumns(next)[1].width).toBeCloseTo(0.3)
  expect(paneColumns(next)[2].width).toBeCloseTo(0.3)
  const opened = withScreenOpenedBeside(
    tab,
    'workers',
    'traces',
    () => 'worker',
  )
  expect(opened && paneColumns(opened).map((c) => c.rows[0].paneId)).toEqual([
    'chat',
    'logs',
    'worker',
  ])
})

it('ungroups a lone row to the side and keeps the grip ordering meaningful', () => {
  const next = withPaneTabDropped(
    tab,
    { paneId: 'logs', tabId: 'logs' },
    { paneId: 'web', kind: 'right' },
    'unused',
  )
  expect(next.paneStacks).toBeUndefined()
  expect(next.paneIds).toEqual(['chat', 'web', 'logs'])
  expect(visualOrder(moveStackFrame(tab, 'logs', 'web'))).toEqual([0, 1, 2])
  expect(moveStackFrame(tab, 'web', 'chat').paneIds).toEqual([
    'web',
    'chat',
    'logs',
  ])
})

it('survives a flat writer inserting and closing among members', () => {
  const inserted = {
    ...tab,
    screens: ['chat', 'ext:browser', 'workers', 'traces'],
    paneIds: ['chat', 'web', 'other', 'logs'],
  }
  expect(visualOrder(inserted)).toEqual([0, 3, 1, 2])
  expect(visualOrder(withPaneRemoved(inserted, 'other'))).toEqual([0, 2, 1])
  const closed = {
    ...tab,
    screens: ['chat', 'traces'],
    paneIds: ['chat', 'logs'],
  }
  expect(visualOrder(closed)).toEqual([0, 1])
})
