// @vitest-environment jsdom

import type { PageRenderProps } from '@iii-dev/console-ui'
import { act, useLayoutEffect } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { WorkspacePanes } from '@/App'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { registerExtPage } from '@/lib/ui-slots'
import type { WorkspaceTab } from '@/lib/workspace-tabs'
import { ExtPage } from '@/pages/Ext'

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: [] }),
}))
vi.mock('@/components/chat/ChatPanel', () => ({
  ChatPanel: ({ visible }: { visible: boolean }) => (
    <span data-chat>{String(visible)}</span>
  ),
}))
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({}))
vi.mock('@/components/PaletteHost', () => ({}))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({}))
vi.mock('@/components/workspace/PaneTabStrip', () => ({
  PaneTabStrip: () => null,
}))
vi.mock('@/components/workspace/pane-controls', () => ({
  PanelDragHandle: () => null,
  ResizeHandle: () => null,
  EdgeAddZone: () => null,
}))
vi.mock('@/pages/Configuration', () => ({}))
vi.mock('@/pages/Workers', () => ({}))
vi.mock('@/pages/TracesV2', () => ({}))

afterEach(() => {
  vi.unstubAllGlobals()
})

it('updates mounted pages when their tab, column or layout changes', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const phone = Object.assign(new EventTarget(), { matches: false })
  vi.stubGlobal('matchMedia', (query: string) =>
    query === '(width < 40rem)'
      ? phone
      : Object.assign(new EventTarget(), { matches: false }),
  )
  const scrollTo = HTMLElement.prototype.scrollTo
  HTMLElement.prototype.scrollTo = vi.fn()
  const container = document.createElement('div')
  const root = createRoot(container)
  let closeRight: (() => void) | undefined
  function Page({ paneId, visible, onRequestClose }: PageRenderProps) {
    useLayoutEffect(() => {
      if (paneId === 'right') closeRight = onRequestClose
    }, [paneId, onRequestClose])
    return <span data-page={paneId}>{String(visible)}</span>
  }
  const unregister = ['one', 'two', 'three'].map((id) =>
    registerExtPage({ id, title: id, scope: id, path: id, render: Page }),
  )
  const show = async (screen: string, mobilePanelIndex: number) => {
    const activeTab: WorkspaceTab = {
      id: 'tab',
      paneIds: ['left', 'right'],
      screens: [screen, 'ext:three'],
      paneTabs: {
        left: [
          { id: 'left', screen: 'ext:one' },
          { id: 'other', screen: 'ext:two' },
          { id: 'chat', screen: 'chat' },
        ],
      },
    }
    const workspace = {
      activeTab,
      activeTabId: activeTab.id,
      tabs: [activeTab],
    } as UseWorkspaceTabsReturn
    await act(() =>
      root.render(
        <WorkspacePanes
          workspace={workspace}
          commandsRef={{ current: null }}
          mobilePanelIndex={mobilePanelIndex}
          onMobilePanelIndexChange={vi.fn()}
          onPaneInteraction={vi.fn()}
          onRequestClosePanes={(_tab, _ids, close) => close()}
          onRequestClosePaneTab={vi.fn()}
        />,
      ),
    )
  }
  const pages = () => Array.from(container.querySelectorAll('[data-page]'))
  const states = () => pages().map((node) => node.textContent)
  try {
    await show('ext:one', 0)
    const first = pages()[0]
    expect(states()).toEqual(['true', 'false', 'true'])
    const chat = () => container.querySelector('[data-chat]')?.textContent
    expect(chat()).toBe('false')
    await show('chat', 0)
    expect(chat()).toBe('true')
    await show('ext:two', 0)
    expect(chat()).toBe('false')
    expect(states()).toEqual(['false', 'true', 'true'])
    await act(() => {
      phone.matches = true
      phone.dispatchEvent(new Event('change'))
    })
    expect(states()).toEqual(['false', 'true', 'false'])
    await show('ext:one', 1)
    expect(states()).toEqual(['false', 'false', 'true'])
    await act(() => {
      phone.matches = false
      phone.dispatchEvent(new Event('change'))
    })
    expect(states()).toEqual(['true', 'false', 'true'])
    expect(pages()[0]).toBe(first)
    await act(() => closeRight?.())
    expect(states()).toEqual(['true', 'false', 'false'])

    await act(() => root.render(<ExtPage pageId="one" />))
    expect(states()).toEqual(['true'])
  } finally {
    await act(() => root.unmount())
    for (const remove of unregister) remove()
    HTMLElement.prototype.scrollTo = scrollTo
  }
})
