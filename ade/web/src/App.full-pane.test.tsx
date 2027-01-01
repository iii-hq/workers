// @vitest-environment jsdom

import type { PageRenderProps } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { WorkspacePanes } from '@/App'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import {
  resetChatsOnScreenForTest,
  setPaneChatShown,
} from '@/lib/chats-on-screen'
import {
  expandPane,
  fullPaneOf,
  noteClosing,
  showAllPanes,
  toggleFullPane,
} from '@/lib/full-pane'
import { focusPane, paneRoot } from '@/lib/pane-focus'
import { registerExtPage } from '@/lib/ui-slots'
import type { WorkspaceTab } from '@/lib/workspace-tabs'

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: [] }),
}))
vi.mock('@/components/chat/ChatPanel', () => ({ ChatPanel: () => null }))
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
  ExpandedPaneBar: ({ onShowAll }: { onShowAll: () => void }) => (
    <button type="button" data-show-all="" onClick={onShowAll} />
  ),
}))
vi.mock('@/pages/Configuration', () => ({}))
vi.mock('@/pages/Workers', () => ({}))
vi.mock('@/pages/TracesV2', () => ({}))

let root: Root
let container: HTMLElement
let phone: EventTarget & { matches: boolean }
let unregister: (() => void)[]
const { scrollTo, scrollIntoView } = HTMLElement.prototype

function Page({ paneId, visible }: PageRenderProps) {
  return <input data-page={paneId} data-visible={String(visible)} />
}

let activeTab: WorkspaceTab
async function show(
  paneIds: string[],
  id = 'tab',
  screens: WorkspaceTab['screens'] = paneIds.map((pane) => `ext:${pane}`),
) {
  activeTab = { id, paneIds, screens }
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
  HTMLElement.prototype.scrollIntoView = vi.fn()
  container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
  unregister = ['a', 'b', 'c', 'd'].map((id) =>
    registerExtPage({ id, title: id, scope: id, path: id, render: Page }),
  )
})
afterEach(async () => {
  await act(() => root.unmount())
  for (const remove of unregister) remove()
  showAllPanes()
  container.remove()
  HTMLElement.prototype.scrollTo = scrollTo
  HTMLElement.prototype.scrollIntoView = scrollIntoView
  vi.unstubAllGlobals()
})

it('fills the tab with one pane and brings the others back as they were', async () => {
  await show(['a', 'b', 'c'])
  const typed = page('a')
  if (typed) typed.value = 'half a sentence'
  await act(() => expandPane(activeTab, 'b'))
  expect(seen()).toEqual(['b'])
  expect(dividers()).toBe(0)
  expect(page('a')?.dataset.visible).toBe('false')
  expect(page('b')?.dataset.visible).toBe('true')
  await act(() => showAllPanes())
  expect(seen()).toEqual(['a', 'b', 'c'])
  expect(dividers()).toBe(2)
  expect(page('a')).toBe(typed)
  expect(page('a')?.value).toBe('half a sentence')
})

it('brings them back when the focus is sent to one of the others', async () => {
  await show(['a', 'b'])
  await act(() => expandPane(activeTab, 'b'))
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
  await act(() => expandPane(activeTab, 'b'))
  await show(['a', 'b', 'c'])
  expect(seen()).toEqual(['a', 'b', 'c'])
  await act(() => expandPane(activeTab, 'b'))
  await show(['a', 'c'])
  expect(seen()).toEqual(['a', 'c'])
})

it('shows a page that is opened into one of the hidden panes', async () => {
  await show(['a', 'b'], 'tab', [null, 'ext:b'])
  await act(() => expandPane(activeTab, 'b'))
  expect(seen()).toEqual(['b'])
  await show(['a', 'b'], 'tab', ['ext:a', 'ext:b'])
  expect(seen()).toEqual(['a', 'b'])
})

it('shows what was opened while another workspace tab was on screen', async () => {
  await show(['a', 'b'])
  await act(() => expandPane(activeTab, 'b'))
  await show(['d'], 'other')
  await show(['a', 'b', 'c'])
  expect(seen()).toEqual(['a', 'b', 'c'])
})

it('has its own way back, also for a pane without a header', async () => {
  await show(['a', 'b'], 'tab', ['ext:a', null])
  expect(container.querySelector('[data-show-all]')).toBeNull()
  await act(() => expandPane(activeTab, 'b'))
  await act(() =>
    container.querySelector<HTMLElement>('[data-show-all]')?.click(),
  )
  expect(seen()).toEqual(['a', 'b'])
  expect(paneRoot('b')?.contains(document.activeElement)).toBe(true)
})

it('belongs to its own workspace tab, and stays while another one is shown', async () => {
  await show(['a', 'b'])
  await act(() => expandPane(activeTab, 'b'))
  await show(['c', 'd'], 'other')
  expect(seen()).toEqual(['c', 'd'])
  await show(['a', 'b'])
  expect(seen()).toEqual(['b'])
})

it('does not fill another workspace tab whose panes have the same ids', async () => {
  await show(['a', 'b'])
  await act(() => expandPane(activeTab, 'b'))
  expect(fullPaneOf(activeTab)).toBe('b')
  expect(fullPaneOf({ ...activeTab, id: 'twin' })).toBeNull()
})

it('does not fill the tab again when its chat comes back', async () => {
  await show(['chat', 'b'])
  await act(() => expandPane(activeTab, 'b'))
  // The panel leaves with its chat, and returns with it.
  await show(['chat'])
  await show(['chat', 'b'])
  expect(seen()).toEqual(['chat', 'b'])
})

it('means nothing on a phone, which shows one pane anyway', async () => {
  await show(['a', 'b'])
  await act(() => expandPane(activeTab, 'b'))
  await act(() => {
    phone.matches = true
    phone.dispatchEvent(new Event('change'))
  })
  expect(seen()).toEqual(['a', 'b'])
})

describe('the key where only the chat is left', () => {
  const chat = (
    panes: string[],
    screens: WorkspaceTab['screens'],
    id = 'tab',
  ) => show(['chat', ...panes], id, ['chat', ...screens])
  const press = async () => {
    const open = vi.fn()
    await act(() => toggleFullPane(activeTab, 'chat', open))
    return open
  }

  it('opens the page closed last, which fills the tab, and then shows both', async () => {
    await chat(['a', 'b'], ['ext:a', 'ext:b'])
    noteClosing(activeTab, 'b')
    noteClosing(activeTab, 'a')
    await chat([], [])
    expect(await press()).toHaveBeenCalledExactlyOnceWith('ext:a')
    // Until it is there, nothing changes.
    expect(seen()).toEqual(['chat'])
    await chat(['new'], ['ext:a'])
    expect(seen()).toEqual(['new'])
    expect(await press()).not.toHaveBeenCalled()
    expect(seen()).toEqual(['chat', 'new'])
  })

  it('opens an empty pane where nothing was closed, and keeps it full for the page picked in it', async () => {
    await chat([], [], 'fresh')
    expect(await press()).toHaveBeenCalledExactlyOnceWith(null)
    await chat(['new'], [null], 'fresh')
    expect(seen()).toEqual(['new'])
    await chat(['new'], ['ext:b'], 'fresh')
    expect(seen()).toEqual(['new'])
  })

  it('keeps what was closed beside one chat apart from another', async () => {
    const alone: WorkspaceTab = {
      id: 'two-chats',
      paneIds: ['chat'],
      screens: ['chat'],
    }
    const opened = () => {
      const open = vi.fn()
      toggleFullPane(alone, 'chat', open)
      showAllPanes()
      return open.mock.calls
    }
    setPaneChatShown('two-chats:chat', 'one')
    noteClosing(
      {
        ...alone,
        paneIds: ['chat', 'panel'],
        screens: ['chat', 'ext:a'],
        paneChats: { panel: 'one' },
      },
      'panel',
    )
    setPaneChatShown('two-chats:chat', 'two')
    expect(opened()).toEqual([[null]])
    setPaneChatShown('two-chats:chat', 'one')
    expect(opened()).toEqual([['ext:a']])
    resetChatsOnScreenForTest()
  })

  it('forgets it when another workspace tab is shown first', async () => {
    await chat([], [], 'one')
    await press()
    await show(['c'], 'two')
    await chat(['new'], ['ext:a'], 'one')
    expect(seen()).toEqual(['chat', 'new'])
  })

  it('does nothing for a page that is alone, and a closed chat is no page', async () => {
    await show(['a'])
    expect(await press()).not.toHaveBeenCalled()
    await show(['chat', 'side'], 'chats', ['chat', 'chat:other'])
    noteClosing(activeTab, 'side')
    await chat([], [], 'chats')
    expect(await press()).toHaveBeenCalledExactlyOnceWith(null)
  })
})
