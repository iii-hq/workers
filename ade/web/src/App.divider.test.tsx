// @vitest-environment jsdom

import { readFileSync } from 'node:fs'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { WorkspacePanes } from '@/App'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { registerExtPage } from '@/lib/ui-slots'

interface Divider {
  onResize: (delta: number) => void
  onCommit: () => void
  onReset: () => void
}
const handle = vi.hoisted(() => ({ current: null as unknown }))
const divider = () => handle.current as Divider

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: [] }),
}))
vi.mock('@/components/chat/ChatPanel', () => ({}))
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({}))
vi.mock('@/components/PaletteHost', () => ({}))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({}))
vi.mock('@/components/workspace/PaneTabStrip', () => ({
  PaneTabStrip: () => null,
}))
vi.mock('@/components/workspace/pane-controls', () => ({
  PanelDragHandle: () => null,
  ResizeHandle: (props: unknown) => {
    handle.current = props
    return null
  },
  EdgeAddZone: () => null,
}))
vi.mock('@/pages/Configuration', () => ({}))
vi.mock('@/pages/Workers', () => ({}))
vi.mock('@/pages/TracesV2', () => ({}))

let root: Root
let container: HTMLDivElement
let unregister: () => void
const draws = vi.fn()
const resizeColumns = vi.fn()

const show = (sizes: number[], paneIds = ['left', 'right']) => {
  const activeTab = {
    id: 'tab',
    paneIds,
    screens: paneIds.map(() => 'ext:one'),
    sizes,
  }
  return act(() =>
    root.render(
      <WorkspacePanes
        workspace={
          {
            activeTab,
            activeTabId: 'tab',
            tabs: [activeTab],
            resizeColumns,
          } as unknown as UseWorkspaceTabsReturn
        }
        commandsRef={{ current: null }}
        mobilePanelIndex={0}
        onMobilePanelIndexChange={vi.fn()}
        onPaneInteraction={vi.fn()}
        onRequestClosePanes={vi.fn()}
        onRequestClosePaneTab={vi.fn()}
      />,
    ),
  )
}
const widths = (paneIds = ['left', 'right']) =>
  paneIds.map((id) =>
    Math.round(
      Number(
        container
          .querySelector<HTMLElement>(`[data-workspace-pane-id="${id}"]`)
          ?.style.getPropertyValue('--panel-grow'),
      ),
    ),
  )

beforeEach(async () => {
  vi.clearAllMocks()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () =>
    Object.assign(new EventTarget(), { matches: false }),
  )
  HTMLElement.prototype.scrollTo = vi.fn() as never
  unregister = registerExtPage({
    id: 'one',
    title: 'one',
    scope: 'one',
    path: 'one',
    render: () => {
      draws()
      return null
    },
  })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await show([0.5, 0.5])
  draws.mockClear()
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  unregister()
  vi.unstubAllGlobals()
})

it('follows the pointer without drawing a page, and saves once at the end', async () => {
  await act(() => {
    for (let step = 0; step < 30; step += 1) divider().onResize(-0.01)
  })
  expect(widths()).toEqual([200, 800])
  expect(draws).not.toHaveBeenCalled()
  expect(resizeColumns).not.toHaveBeenCalled()

  await act(() => divider().onCommit())
  expect(resizeColumns).toHaveBeenCalledTimes(1)
  expect(resizeColumns.mock.calls[0][0]).toBe('tab')
  const saved = resizeColumns.mock.calls[0][1] as number[]
  expect(saved.map((size) => Math.round(size * 100))).toEqual([20, 80])
  expect(widths()).toEqual([200, 800])
  await show(saved)
  expect(widths()).toEqual([200, 800])
})

it('keeps the widths of a drag when something else draws the panes meanwhile', async () => {
  await act(() => divider().onResize(-0.1))
  await show([0.5, 0.5])
  expect(widths()).toEqual([400, 600])
  await act(() => divider().onCommit())
  expect(widths()).toEqual([400, 600])
})

it('goes back to the stored widths when a column is opened during a drag', async () => {
  await act(() => divider().onResize(-0.2))
  expect(widths()).toEqual([300, 700])
  const panes = ['left', 'right', 'new']
  await show([0.5, 0.25, 0.25], panes)
  expect(widths(panes)).toEqual([500, 250, 250])
})

it('saves nothing for a drag that ends where it began', async () => {
  await act(() => {
    divider().onResize(-0.1)
    divider().onResize(0.1)
  })
  await act(() => divider().onCommit())
  expect(resizeColumns).not.toHaveBeenCalled()
  expect(widths()).toEqual([500, 500])
})

it('evens the columns out on a double click', async () => {
  await show([0.3, 0.7])
  await act(() => divider().onReset())
  expect(widths()).toEqual([500, 500])
  expect(resizeColumns).toHaveBeenCalledWith('tab', [0.5, 0.5])
})

it('does not pass the width on to what is inside a pane', () => {
  const css = readFileSync('src/index.css', 'utf8')
  expect(css).toMatch(/@property --panel-grow \{[^}]*inherits: false;/)
})
