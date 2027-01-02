import { describe, expect, it } from 'vitest'
import {
  canDropPaneTab,
  paneBodyTarget,
  paneTabMoves,
  withPaneTabDropped,
} from './pane-tab-drop'
import { paneTabIds, paneTabsOf } from './pane-tabs'
import {
  MAX_COLUMNS,
  tabPaneIds,
  tabSizes,
  type WorkspaceTab,
} from './workspace-tabs'

const tab: WorkspaceTab = {
  id: 'home',
  paneIds: ['chat', 'pages', 'tools'],
  screens: ['chat', 'ext:ide', 'workers'],
  sizes: [0.25, 0.5, 0.25],
  paneTabs: {
    pages: [
      { id: 'pages', screen: 'traces' },
      { id: 'editor', screen: 'ext:ide' },
      { id: 'web', screen: 'ext:browser' },
    ],
  },
}
const editor = { paneId: 'pages', tabId: 'editor' }
const tools = { paneId: 'tools', tabId: 'tools' }
const chat = { paneId: 'chat', tabId: 'chat' }
const intoTools = { paneId: 'tools', kind: 'into' } as const
const intoPages = { paneId: 'pages', kind: 'into' } as const

describe('a tab dropped in the workspace', () => {
  it('shows it in the other pane and leaves its right neighbour on show', () => {
    const next = withPaneTabDropped(tab, editor, intoTools, 'new')
    expect(next.screens).toEqual(['chat', 'ext:browser', 'ext:ide'])
    expect(paneTabIds(next)).toEqual([
      'chat',
      'pages',
      'web',
      'tools',
      'editor',
    ])
    expect(tabSizes(next)).toEqual(tab.sizes)
  })

  it('inserts at the gap and shares out the last tab’s space as for close', () => {
    const next = withPaneTabDropped(tab, tools, { ...intoPages, gap: 1 }, 'new')
    expect(tabPaneIds(next)).toEqual(['chat', 'pages'])
    expect(paneTabIds(next)).toEqual([
      'chat',
      'pages',
      'tools',
      'editor',
      'web',
    ])
    expect(next.screens).toEqual(['chat', 'workers'])
    expect(tabSizes(next)).toEqual([1 / 3, 2 / 3])
  })

  it.each(['left', 'right'] as const)(
    'splits just the target on its %s',
    (kind) => {
      const next = withPaneTabDropped(
        tab,
        editor,
        { paneId: 'tools', kind },
        'new',
      )
      expect(tabPaneIds(next)).toEqual([
        'chat',
        'pages',
        ...(kind === 'left' ? ['new', 'tools'] : ['tools', 'new']),
      ])
      expect(tabSizes(next)).toEqual([0.25, 0.5, 0.125, 0.125])
      expect(paneTabsOf(next, 'new')).toEqual([
        { id: 'editor', screen: 'ext:ide' },
      ])
    },
  )

  it('counts gaps before removal in both directions without switching tabs', () => {
    for (const [gap, order] of [
      [0, ['editor', 'pages', 'web']],
      [3, ['pages', 'web', 'editor']],
    ] as const) {
      const next = withPaneTabDropped(tab, editor, { ...intoPages, gap }, 'new')
      expect(paneTabsOf(next, 'pages').map((t) => t.id)).toEqual(order)
      expect(next.screens).toEqual(tab.screens)
    }
    for (const gap of [1, 2, 4]) {
      expect(
        withPaneTabDropped(tab, editor, { ...intoPages, gap }, 'new'),
      ).toBe(tab)
    }
  })

  it('keeps a chat in its own frame and allows it only at a side', () => {
    const next = withPaneTabDropped(
      tab,
      chat,
      { paneId: 'tools', kind: 'right' },
      'new',
    )
    expect(tabPaneIds(next)).toEqual(['pages', 'tools', 'chat'])
    expect(next.screens).toEqual(['ext:ide', 'workers', 'chat'])
    expect(canDropPaneTab(tab, chat, intoPages)).toBe(false)
    expect(canDropPaneTab(tab, editor, { paneId: 'chat', kind: 'into' })).toBe(
      false,
    )
    expect(canDropPaneTab(tab, chat, { paneId: 'pages', kind: 'left' })).toBe(
      false,
    )
  })

  it('rejects duplicate pages, including a tab behind the destination', () => {
    const other = {
      ...tab,
      paneTabs: {
        ...tab.paneTabs,
        tools: [
          { id: 'tools', screen: 'workers' },
          { id: 'other-web', screen: 'ext:browser' },
        ],
      },
    }
    const web = { paneId: 'pages', tabId: 'web' }
    expect(canDropPaneTab(other, web, intoTools)).toBe(false)
    expect(withPaneTabDropped(other, web, intoTools, 'new')).toBe(other)
  })

  it('keeps distinct page keys when the first tab leaves a pair', () => {
    const pair = {
      ...tab,
      paneTabs: { pages: paneTabsOf(tab, 'pages').slice(0, 2) },
    }
    const next = withPaneTabDropped(
      pair,
      { paneId: 'pages', tabId: 'pages' },
      intoTools,
      'new',
    )
    expect(paneTabIds(next)).toEqual(['chat', 'editor', 'tools', 'pages'])
    expect(paneTabsOf(next, 'pages')[0].screen).toBe('ext:ide')
  })

  it('rejects stale sources, missing targets and splits at the ceiling', () => {
    expect(canDropPaneTab(tab, { ...editor, tabId: 'gone' }, intoTools)).toBe(
      false,
    )
    expect(canDropPaneTab(tab, editor, { paneId: 'gone', kind: 'right' })).toBe(
      false,
    )
    const full = {
      ...tab,
      columns: MAX_COLUMNS,
      paneIds: [
        ...tabPaneIds(tab),
        ...Array.from({ length: MAX_COLUMNS - 3 }, (_, i) => String(i)),
      ],
    }
    expect(
      canDropPaneTab(full, editor, { paneId: 'pages', kind: 'right' }),
    ).toBe(false)
  })

  it('offers only possible moves', () => {
    expect(paneTabMoves(tab, editor).map((m) => m.label)).toEqual([
      'Move to the pane on the right',
      'Move to a new pane on the right',
      'Move to a new pane below',
    ])
    expect(paneTabMoves(tab, tools)).toEqual([
      { label: 'Move to the pane on the left', target: intoPages },
    ])
    expect(paneTabMoves(tab, chat)).toEqual([])
  })

  it('uses the outer quarters up to 160 pixels', () => {
    for (const [width, edge] of [
      [400, 100],
      [1200, 160],
    ]) {
      expect(paneBodyTarget('p', edge - 1, width).kind).toBe('left')
      expect(paneBodyTarget('p', edge + 1, width).kind).toBe('into')
      expect(paneBodyTarget('p', width - edge - 1, width).kind).toBe('into')
      expect(paneBodyTarget('p', width - edge + 1, width).kind).toBe('right')
    }
  })
})

it('picks the closest proportional edge and keeps corners deterministic', () => {
  const target = (x: number, y: number) =>
    paneBodyTarget('p', x, 400, y, 1000).kind
  expect(target(200, 159)).toBe('above')
  expect(target(200, 161)).toBe('into')
  expect(target(200, 841)).toBe('below')
  expect(target(50, 80)).toBe('left')
  expect(target(350, 79)).toBe('above')
  expect(target(395, 950)).toBe('right')
})
