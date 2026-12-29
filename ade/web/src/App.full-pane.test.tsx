// @vitest-environment jsdom

import type { PageRenderProps } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { WorkspacePanes } from '@/App'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { getFullPane, setFullPane } from '@/lib/full-pane'
import { focusPane, paneRoot } from '@/lib/pane-focus'
import { registerExtPage } from '@/lib/ui-slots'
import type { WorkspaceTab } from '@/lib/workspace-tabs'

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
  ResizeHandle: () => <hr data-divider="" />,
  EdgeAddZone: () => null,
}))
vi.mock('@/pages/Configuration', () => ({}))
vi.mock('@/pages/Workers', () => ({}))
vi.mock('@/pages/TracesV2', () => ({}))

let root: Root
let container: HTMLElement
let phone: EventTarget & { matches: boolean }
let unregister: (() => void)[]
const scrollTo = HTMLElement.prototype.scrollTo

function Page({ paneId, visible }: PageRenderProps) {
  return <input data-page={paneId} data-visible={String(visible)} />
}

async function show(paneIds: string[], id = 'tab') {
  const activeTab: WorkspaceTab = {
    id,
    paneIds,
    screens: paneIds.map((pane) => `ext:${pane}` as const),
  }
  const workspace = {
    activeTab,
    activeTabId: id,
    tabs: [activeTab],
  } as UseWorkspaceTabsReturn
  await act(() =>
    root.render(
      <WorkspacePanes
        workspace={workspace}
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
const seen = () =>
  [...container.querySelectorAll<HTMLElement>('[data-workspace-pane-id]')]
    .filter((pane) => !pane.hasAttribute('data-pane-away'))
    .map((pane) => pane.dataset.workspacePaneId)
const page = (pane: string) =>
  container.querySelector<HTMLInputElement>(`[data-page="${pane}"]`)
const dividers = () => container.querySelectorAll('[data-divider]').length

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  phone = Object.assign(new EventTarget(), { matches: false })
  vi.stubGlobal('matchMedia', (query: string) =>
    query === '(width < 40rem)'
      ? phone
      : Object.assign(new EventTarget(), { matches: false }),
  )
  HTMLElement.prototype.scrollTo = vi.fn()
  container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
  unregister = ['a', 'b', 'c', 'd'].map((id) =>
    registerExtPage({ id, title: id, scope: id, path: id, render: Page }),
  )
})
afterEach(async () => {
  await act(() => root.unmount())
  for (const remove of unregister) remove()
  setFullPane(null)
  container.remove()
  HTMLElement.prototype.scrollTo = scrollTo
  vi.unstubAllGlobals()
})

it('fills the tab with one pane and brings the others back as they were', async () => {
  await show(['a', 'b', 'c'])
  const typed = page('a')
  if (typed) typed.value = 'half a sentence'
  await act(() => setFullPane('b'))
  expect(seen()).toEqual(['b'])
  expect(dividers()).toBe(0)
  expect(page('a')?.dataset.visible).toBe('false')
  expect(page('b')?.dataset.visible).toBe('true')
  await act(() => setFullPane(null))
  expect(seen()).toEqual(['a', 'b', 'c'])
  expect(dividers()).toBe(2)
  expect(page('a')).toBe(typed)
  expect(page('a')?.value).toBe('half a sentence')
})

it('brings them back when the focus is sent to one of the others', async () => {
  await show(['a', 'b'])
  await act(() => setFullPane('b'))
  await act(() => {
    const target = paneRoot('b')
    if (target) focusPane(target)
  })
  expect(seen()).toEqual(['b'])
  await act(() => {
    const target = paneRoot('a')
    if (target) focusPane(target)
    // At once: what is hidden can't take the focus.
    expect(target?.hasAttribute('data-pane-away')).toBe(false)
  })
  expect(seen()).toEqual(['a', 'b'])
  expect(paneRoot('a')?.contains(document.activeElement)).toBe(true)
})

it('shows a pane that is opened, and all of them when the full one closes', async () => {
  await show(['a', 'b'])
  await act(() => setFullPane('b'))
  await show(['a', 'b', 'c'])
  expect(seen()).toEqual(['a', 'b', 'c'])
  await act(() => setFullPane('b'))
  await show(['a', 'c'])
  expect(seen()).toEqual(['a', 'c'])
})

it('belongs to its own workspace tab, and stays while another one is shown', async () => {
  await show(['a', 'b'])
  await act(() => setFullPane('b'))
  await show(['c', 'd'], 'other')
  expect(seen()).toEqual(['c', 'd'])
  await show(['a', 'b'])
  expect(seen()).toEqual(['b'])
  expect(getFullPane()).toBe('b')
})

it('means nothing on a phone, which shows one pane anyway', async () => {
  await show(['a', 'b'])
  await act(() => setFullPane('b'))
  await act(() => {
    phone.matches = true
    phone.dispatchEvent(new Event('change'))
  })
  expect(seen()).toEqual(['a', 'b'])
})
