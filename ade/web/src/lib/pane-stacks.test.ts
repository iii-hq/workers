// @vitest-environment jsdom
import { afterEach, expect, it } from 'vitest'
import * as old from './__fixtures__/flat-layout'
import {
  neighborPane,
  paneColumns,
  readStacks,
  visualOrder,
} from './pane-stacks'
import { paneTabIds } from './pane-tabs'
import {
  MAX_COLUMNS,
  parseWorkspaceTabs,
  type WorkspaceTab,
} from './workspace-tabs'

const group = [
  { paneId: 'b', weight: 3 },
  { paneId: 'a', weight: 1 },
]
const tab: WorkspaceTab = {
  id: 'home',
  screens: ['chat', 'traces', 'workers'],
  paneIds: ['c', 'a', 'b'],
  sizes: [0.5, 0.25, 0.25],
  paneStacks: [group],
  paneTabs: {
    a: [
      { id: 'a', screen: 'traces' },
      { id: 'file', screen: 'ext:ide' },
    ],
  },
}

afterEach(() => localStorage.removeItem('iii-workspace-tabs'))

it('places a stack at its first slot and orders rows by frame id', () => {
  const columns = paneColumns(tab)
  expect(columns.map((c) => c.width)).toEqual([0.5, 0.5])
  expect(columns[1].rows.map((r) => [r.index, r.top, r.height])).toEqual([
    [2, 0, 0.75],
    [1, 0.75, 0.25],
  ])
  expect(visualOrder(tab)).toEqual([0, 2, 1])
  expect(neighborPane(tab, 'c', 'right')).toBe('b')
  expect(neighborPane(tab, 'a', 'left')).toBe('c')
  expect(neighborPane(tab, 'b', 'right')).toBeUndefined()
})

it('rejects malformed and overlapping groups without hiding any pane', () => {
  for (const raw of [
    null,
    {},
    [null],
    [[null, {}]],
    [group.slice(1)],
    [[group[0], group[0]]],
    ...[0, -1, NaN, Infinity, '3'].map((weight) => [
      [group[0], { paneId: 'a', weight }],
    ]),
  ]) {
    const [parsed] = parseWorkspaceTabs({ tabs: [{ ...tab, paneStacks: raw }] })
    expect(readStacks(parsed)).toEqual([])
    expect(visualOrder(parsed)).toEqual([0, 1, 2])
  }
  const other = [group[0], { paneId: 'c', weight: 2 }]
  expect(readStacks({ ...tab, paneStacks: [group, other] })).toEqual([group])
})

it('counts frames, even with 64 slots or no stored ids', () => {
  const full = {
    id: 'x',
    screens: Array(MAX_COLUMNS).fill(null),
    paneStacks: [
      [
        { paneId: 'x:pane:63', weight: 1 },
        { paneId: 'x:pane:0', weight: 1 },
      ],
    ],
  }
  expect(paneColumns(full)).toHaveLength(MAX_COLUMNS - 1)
  expect(new Set(visualOrder(full)).size).toBe(MAX_COLUMNS)
  expect(visualOrder(full).slice(0, 3)).toEqual([63, 0, 1])
})

const document = { tabs: [tab], activeTabId: 'home' }

it.each(['online', 'offline'])(
  'round-trips a resize through the earlier %s console',
  (mode) => {
    const resize: old.WorkspaceTransform = (state) => ({
      ...state,
      tabs: state.tabs.map((t) => ({ ...t, sizes: [0.4, 0.3, 0.3] })),
    })
    const flat = old.parseWorkspaceTabs(document)[0]
    expect(flat.screens).toEqual(['chat', 'traces', 'workers'])
    const key = 'iii-workspace-tabs'
    function offline() {
      localStorage.setItem(key, JSON.stringify(document))
      old.persistLocal(resize(old.loadLocal()))
      return JSON.parse(localStorage.getItem(key) ?? '{}')
    }
    const saved =
      mode === 'online'
        ? old.workspaceLayoutTransform(resize)(document)
        : offline()
    const [again] = parseWorkspaceTabs(saved)
    expect(again.paneStacks).toEqual(tab.paneStacks)
    expect(again.sizes).toEqual([0.4, 0.3, 0.3])
    expect(paneTabIds(again)).toEqual(['c', 'a', 'file', 'b'])
    expect(visualOrder(again)).toEqual([0, 2, 1])
  },
)
