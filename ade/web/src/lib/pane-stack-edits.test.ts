import { expect, it } from 'vitest'
import { SerializedConfigWriter } from '@/hooks/lib/serialized-config-writer'
import { workspaceLayoutTransform } from '@/hooks/use-workspace-tabs'
import * as old from './__fixtures__/flat-layout'
import { paneColumns, visualOrder } from './pane-stacks'
import { paneDropEdit, withPaneTabDropped } from './pane-tab-drop'
import { paneTabIds, withPaneTabAdded } from './pane-tabs'
import {
  MAX_COLUMNS,
  parseWorkspaceTabs,
  swappedPlacement,
  tabPaneIds,
  tabSizes,
  type WorkspaceTab,
  withPaneRemoved,
} from './workspace-tabs'

const tab: WorkspaceTab = {
  id: 'w',
  paneIds: ['c', 'p'],
  screens: ['chat', 'traces'],
  sizes: [0.6, 0.4],
  paneTabs: {
    p: [
      { id: 'p', screen: 'traces' },
      { id: 'ide', screen: 'ext:ide' },
      { id: 'web', screen: 'ext:browser' },
    ],
  },
}
const source = { paneId: 'p', tabId: 'ide' }
const below = { paneId: 'p', kind: 'below' } as const
const split = () => withPaneTabDropped(tab, source, below, 'new')

it('halves only the target and allows another row above it', () => {
  const two = split()
  const three = withPaneTabDropped(
    two,
    { paneId: 'p', tabId: 'web' },
    { paneId: 'new', kind: 'above' },
    'third',
  )
  expect(tabSizes(three)).toEqual([0.6, 0.2, 0.1, 0.1])
  expect(paneColumns(three)[1].rows.map((r) => [r.paneId, r.height])).toEqual([
    ['p', 0.5],
    ['third', 0.25],
    ['new', 0.25],
  ])
  expect(paneTabIds(three)).toEqual(['c', 'p', 'web', 'ide'])
  const closed = withPaneRemoved(three, 'third')
  expect(paneColumns(closed)[1].width).toBeCloseTo(0.4)
  expect(withPaneRemoved(closed, 'new').paneStacks).toBeUndefined()
})

it('moves a lone pane, reorders in a stack and joins without losing page identities', () => {
  const stacked = withPaneTabDropped(
    tab,
    { paneId: 'c', tabId: 'c' },
    below,
    'unused',
  )
  expect(visualOrder(stacked)).toEqual([0, 1])
  expect(tabPaneIds(stacked)).toEqual(['p', 'c'])
  const two = split()
  const moved = withPaneTabDropped(
    two,
    { paneId: 'new', tabId: 'ide' },
    { paneId: 'p', kind: 'above' },
    'unused',
  )
  expect(visualOrder(moved)).toEqual([0, 2, 1])
  expect(moved.sizes).toEqual(two.sizes)
  const back = withPaneTabDropped(
    moved,
    { paneId: 'new', tabId: 'ide' },
    { paneId: 'p', kind: 'into' },
    'unused',
  )
  expect(back.paneStacks).toBeUndefined()
  expect(paneTabIds(back)).toEqual(['c', 'p', 'web', 'ide'])
  expect(tabSizes(back)[1]).toBeCloseTo(0.4)
})

it('rejects a missing target, a changed grip, a duplicate frame and overflow', () => {
  expect(
    withPaneTabDropped(tab, source, { kind: 'above', paneId: 'gone' }, 'n'),
  ).toBe(tab)
  expect(withPaneTabDropped(tab, source, below, 'c')).toBe(tab)
  const full = {
    ...tab,
    columns: MAX_COLUMNS,
    paneIds: [
      ...tabPaneIds(tab),
      ...Array.from({ length: MAX_COLUMNS - 2 }, (_, i) => String(i)),
    ],
  }
  expect(withPaneTabDropped(full, source, below, 'n')).toBe(full)
  const two = split()
  const drop = paneDropEdit(two, { paneId: 'new', tabId: 'ide' }, below, 'n')
  const edited = withPaneTabAdded(two, 'new', 'workers', () => 'workers')
  expect(drop(edited)).toBe(edited)
})

it('rebases a split on the previous console’s write, keeping its page and the new id', async () => {
  const edit = paneDropEdit(tab, source, below, 'stable')
  let server: Record<string, unknown> = { tabs: [tab], activeTabId: 'w' }
  let writes = 0
  const writer = new SerializedConfigWriter({
    readRemote: async () => server,
    readCached: () => server,
    publish: () => {},
    retryOn: () => true,
    writeRemote: async (value) => {
      if (!writes++) {
        server = old.workspaceLayoutTransform((state) => ({
          ...state,
          tabs: state.tabs.map((t) =>
            withPaneTabAdded(t, 'p', 'workers', () => 'remote'),
          ),
        }))(server)
        throw new Error('conflict')
      }
      server = value
    },
  })
  const optimistic = writer.enqueue(
    workspaceLayoutTransform((state) => ({
      ...state,
      tabs: state.tabs.map(edit),
    })),
  )
  await writer.whenIdle()
  const [next] = parseWorkspaceTabs(server)
  expect(writes).toBe(2)
  expect(next.paneStacks).toEqual(parseWorkspaceTabs(optimistic)[0].paneStacks)
  expect(tabPaneIds(next)).toEqual(['c', 'p', 'stable'])
  expect(paneTabIds(next)).toEqual(['c', 'p', 'web', 'remote', 'ide'])
})

it('replaces the adjacent chat in place even when it is the second flat slot in its stack', () => {
  const original = {
    id: 'home',
    screens: ['workers', 'traces', 'chat:pinned'],
    paneIds: ['w', 't', 'c'],
    paneStacks: [
      [
        { paneId: 'c', weight: 2 },
        { paneId: 't', weight: 1 },
      ],
    ],
  }
  const result = swappedPlacement(
    original,
    'ext:ide',
    {
      relativeTo: 'workers',
      reuseBeside: true,
    },
    () => 'new',
  )
  expect(result?.replacedPaneId).toBe('c')
  expect(result?.tab.paneStacks?.[0][0]).toEqual({ paneId: 'new', weight: 2 })
  expect(result?.tab.screens).toEqual(['workers', 'traces', 'ext:ide'])
})
