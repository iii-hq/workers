import { expect, it } from 'vitest'
import { resizeRows, withRowHeights } from './pane-heights'
import { paneColumns } from './pane-stacks'
import { parseWorkspaceTabs, type WorkspaceTab } from './workspace-tabs'

const tab: WorkspaceTab = {
  id: 'w',
  paneIds: ['a', 'b', 'c'],
  screens: ['workers', 'traces', 'chat'],
  sizes: [0.1, 0.5, 0.4],
  paneStacks: [
    [
      { paneId: 'a', weight: 2 },
      { paneId: 'b', weight: 3 },
      { paneId: 'c', weight: 5 },
    ],
  ],
}
it('clamps only the two neighbors and reloads without changing width', () => {
  const [column] = paneColumns(tab)
  const change = resizeRows(column, 1, 10)
  expect(change.heights[1]).toBeCloseTo(0.12)
  const next = withRowHeights(tab, change)
  const [saved] = parseWorkspaceTabs(
    JSON.parse(JSON.stringify({ tabs: [next] })),
  )
  expect(saved.sizes).toEqual(tab.sizes)
  expect(paneColumns(saved)[0].rows[2].height).toBe(0.5)
  expect(paneColumns(saved)[0].rows[0].height).toBeCloseTo(0.38)
  expect(resizeRows(column, 1, 'reset').heights).toEqual([1 / 3, 1 / 3, 1 / 3])
})
it('cannot resize a stack that changed during a drag', () => {
  const change = resizeRows(paneColumns(tab)[0], 2, -0.1)
  const altered = { ...tab, paneStacks: undefined }
  expect(withRowHeights(altered, change)).toBe(altered)
})
