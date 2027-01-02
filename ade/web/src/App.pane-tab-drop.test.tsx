// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { WorkspacePanes } from '@/App'
import {
  type UseWorkspaceTabsReturn,
  useWorkspaceTabs,
} from '@/hooks/use-workspace-tabs'
import {
  fetchWorkspaceLayout,
  setWorkspaceLayout,
  type WorkspaceLayoutValue,
} from '@/lib/workspace-layout'

vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<typeof import('@/lib/iii-client')>()),
  getIiiClient: async () => ({ on: vi.fn(), observe: vi.fn() }),
}))
vi.mock('@/lib/workspace-layout', async (original) => ({
  ...(await original<typeof import('@/lib/workspace-layout')>()),
  fetchWorkspaceLayout: vi.fn(),
  setWorkspaceLayout: vi.fn(),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: [] }),
}))
vi.mock('@/components/chat/ChatPanel', () => ({ ChatPanel: () => null }))
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({}))
vi.mock('@/components/PaletteHost', () => ({}))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({}))
vi.mock('@/components/workspace/pane-controls', async (original) => ({
  ...(await original<typeof import('@/components/workspace/pane-controls')>()),
  ResizeHandle: () => null,
  EdgeAddZone: () => null,
}))
vi.mock('@/pages/Configuration', () => ({}))
vi.mock('@/pages/Ext', () => ({ ExtPage: () => null }))
vi.mock('@/pages/Workers', () => ({ Workers: () => null }))
vi.mock('@/pages/TracesV2', () => ({ TracesV2: () => null }))

let workspace: UseWorkspaceTabsReturn
let mobilePanel: number
let server: WorkspaceLayoutValue
let root: Root
let host: HTMLDivElement

function Panes() {
  workspace = useWorkspaceTabs()
  const [index, setIndex] = useState(0)
  mobilePanel = index
  return (
    <WorkspacePanes
      workspace={workspace}
      commandsRef={{ current: null }}
      mobilePanelIndex={index}
      onMobilePanelIndexChange={setIndex}
      onPaneInteraction={vi.fn()}
      onRequestClosePanes={(_tab, _ids, close) => close()}
      onRequestClosePaneTab={vi.fn()}
    />
  )
}

/** Show the workspace on a phone or a desktop, without motion. */
async function render(phone: boolean) {
  vi.stubGlobal('matchMedia', (query: string) =>
    Object.assign(new EventTarget(), {
      matches: query.includes('reduced-motion')
        ? true
        : query === '(width < 40rem)'
          ? phone
          : !phone,
    }),
  )
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <Panes />
      </QueryClientProvider>,
    ),
  )
  await vi.waitFor(() => expect(workspace.layoutSource).toBe('server'))
}

const scrollTo = HTMLElement.prototype.scrollTo

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  HTMLElement.prototype.scrollTo = vi.fn()
  server = { activeTabId: 'home' }
  vi.mocked(fetchWorkspaceLayout).mockImplementation(async () =>
    structuredClone(server),
  )
  vi.mocked(setWorkspaceLayout).mockImplementation(async (value) => {
    server = structuredClone(value)
  })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  HTMLElement.prototype.scrollTo = scrollTo
  vi.unstubAllGlobals()
})

async function split({ phone = false, several = false } = {}) {
  server.tabs = [
    {
      id: 'home',
      screens: ['chat', 'traces', 'workers'],
      paneIds: ['pane-chat', 'logs', 'tools'],
      paneTabs: several
        ? {
            tools: [
              { id: 'tools', screen: 'workers' },
              { id: 'editor', screen: 'ext:ide' },
            ],
          }
        : undefined,
    },
  ]
  await render(phone)
  for (const id of ['pane-chat', 'logs', 'tools']) {
    vi.spyOn(pane(id), 'getBoundingClientRect').mockReturnValue(
      new DOMRect(0, 0, 400, 600),
    )
  }
}

function element(selector: string) {
  const el = host.querySelector<HTMLElement>(selector)
  if (!el) throw new Error(`Missing ${selector}`)
  return el
}
const pane = (id: string) => element(`[data-workspace-pane-id="${id}"]`)
const grip = (id: string) =>
  element(`[data-workspace-pane-id="${id}"] [aria-label^="reorder panel"]`)
const tab = (id: string) => element(`[role="tab"][data-pane-tab-id="${id}"]`)

async function drag(el: HTMLElement, type: string, clientX = 200) {
  const event = Object.assign(
    new MouseEvent(type, { bubbles: true, cancelable: true, clientX }),
    {
      dataTransfer: { setData: vi.fn(), setDragImage: vi.fn() },
    },
  )
  await act(async () => {
    el.dispatchEvent(event)
  })
  return event.defaultPrevented
}

it('uses the grip of a lone tab to join another pane, without extra strips', async () => {
  await split()
  expect(host.querySelector('[data-pane-tab-strip]')).toBeNull()
  const original = workspace.activeTab
  await drag(grip('logs'), 'dragstart')
  expect(await drag(pane('tools'), 'dragover')).toBe(true)
  expect(pane('tools').querySelector('[data-tab-drop="into"]')).toBeTruthy()
  expect(workspace.activeTab).toEqual(original)
  await act(async () => {
    document.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
    )
  })
  expect(host.querySelector('[data-tab-drop]')).toBeNull()
  await drag(pane('tools'), 'drop')
  await drag(grip('logs'), 'dragstart')
  await drag(pane('tools'), 'dragover')
  await drag(document.body, 'drop')
  expect(host.querySelector('[data-tab-drop]')).toBeNull()
  expect(workspace.activeTab).toEqual(original)
  await drag(grip('logs'), 'dragstart')
  await drag(pane('tools'), 'dragover')
  await drag(pane('tools'), 'drop')
  expect(workspace.activeTab.screens).toEqual(['chat', 'traces'])
  expect(workspace.activeTab.paneTabs?.tools.map((t) => t.id)).toEqual([
    'tools',
    'logs',
  ])
  await drag(tab('logs'), 'dragstart')
  expect(await drag(pane('pane-chat'), 'dragover')).toBe(false)
  expect(host.querySelector('[data-tab-drop]')).toBeNull()
  await drag(pane('tools'), 'dragover', 390)
  expect(pane('tools').querySelector('[data-tab-drop="right"]')).toBeTruthy()
  await drag(pane('tools'), 'drop', 390)
  expect(workspace.activeTab.screens).toEqual(['chat', 'workers', 'traces'])
})

it('drops the grip of a lone tab to the far side of another pane', async () => {
  await split()
  await drag(grip('logs'), 'dragstart')
  await drag(pane('tools'), 'dragover', 390)
  expect(pane('tools').querySelector('[data-tab-drop="right"]')).toBeTruthy()
  await drag(pane('tools'), 'drop', 390)
  expect(workspace.activeTab.paneIds).toEqual(['pane-chat', 'tools', 'logs'])
  expect(host.querySelector('[data-pane-tab-strip]')).toBeNull()
})

it('reorders a chat by its grip when the middle cannot take it', async () => {
  await split()
  await drag(grip('pane-chat'), 'dragstart')
  await drag(pane('logs'), 'dragover')
  expect(pane('logs').dataset.panelDragState).toBe('target')
  expect(host.querySelector('[data-tab-drop]')).toBeNull()
  await drag(pane('logs'), 'drop')
  expect(workspace.activeTab.paneIds).toEqual(['logs', 'pane-chat', 'tools'])
})

it('falls back to reordering when the destination has the same page', async () => {
  server.tabs = [
    {
      id: 'home',
      screens: ['workers', 'workers'],
      paneIds: ['first', 'second'],
    },
  ]
  await render(false)
  vi.spyOn(pane('second'), 'getBoundingClientRect').mockReturnValue(
    new DOMRect(0, 0, 400, 600),
  )
  await drag(grip('first'), 'dragstart')
  await drag(pane('second'), 'dragover')
  expect(pane('second').dataset.panelDragState).toBe('target')
  await drag(pane('second'), 'drop')
  expect(workspace.activeTab.paneIds).toEqual(['second', 'first'])
})

it('moves a pane with several tabs intact by its grip', async () => {
  await split({ several: true })
  await drag(grip('tools'), 'dragstart')
  await drag(pane('logs'), 'dragover')
  expect(pane('logs').dataset.panelDragState).toBe('target')
  await drag(pane('logs'), 'drop')
  expect(workspace.activeTab.paneIds).toEqual(['pane-chat', 'tools', 'logs'])
  expect(workspace.activeTab.paneTabs?.tools.map((t) => t.id)).toEqual([
    'tools',
    'editor',
  ])
})

it('marks the strip gap without moving tabs until the drop', async () => {
  await split({ several: true })
  vi.spyOn(tab('tools'), 'getBoundingClientRect').mockReturnValue(
    new DOMRect(0, 0, 120, 36),
  )
  await drag(grip('logs'), 'dragstart')
  await drag(tab('tools'), 'dragover', 10)
  expect(tab('tools').querySelector('[data-tab-insertion]')).toBeTruthy()
  expect(host.querySelector('[data-tab-drop]')).toBeNull()
  expect(workspace.activeTab.screens).toEqual(['chat', 'traces', 'workers'])
  await drag(tab('tools'), 'drop', 10)
  expect(workspace.activeTab.paneTabs?.tools.map((t) => t.id)).toEqual([
    'logs',
    'tools',
    'editor',
  ])
  const order = ['logs', 'tools', 'editor']
  for (const [index, id] of order.entries()) {
    vi.spyOn(tab(id), 'getBoundingClientRect').mockReturnValue(
      new DOMRect(120 * index, 0, 120, 36),
    )
  }
  await drag(tab('logs'), 'dragstart')
  await drag(tab('tools'), 'dragover', 230)
  expect(tab('editor').querySelector('[data-tab-insertion]')).toBeTruthy()
  await drag(tab('tools'), 'drop', 230)
  expect(workspace.activeTab.paneTabs?.tools.map((t) => t.id)).toEqual([
    'tools',
    'logs',
    'editor',
  ])
})

it('offers only possible moves from the keyboard and follows a moved tab on touch', async () => {
  await split({ phone: true, several: true })
  expect(tab('tools').draggable).toBe(false)
  await act(async () => {
    tab('tools').dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'F10',
        shiftKey: true,
        bubbles: true,
      }),
    )
  })
  const items = () => [
    ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
  ]
  const expectMenu = (labels: string[]) =>
    vi.waitFor(() =>
      expect(items().map((el) => el.textContent)).toEqual(labels),
    )
  await expectMenu([
    'Move right',
    'Move to the pane on the left',
    'Move to a new pane on the right',
    'Move to a new pane below',
  ])
  await act(async () => items()[1].click())
  await vi.waitFor(() => {
    expect(workspace.activeTab.screens).toEqual(['chat', 'workers', 'ext:ide'])
    expect(mobilePanel).toBe(1)
  })
  await act(async () =>
    tab('tools').querySelector<HTMLButtonElement>('[data-tab-menu]')?.click(),
  )
  await expectMenu([
    'Move left',
    'Move to the pane on the right',
    'Move to a new pane on the right',
    'Move to a new pane below',
  ])
  await act(async () => items()[2].click())
  await vi.waitFor(() => {
    expect(workspace.activeTab.screens).toEqual([
      'chat',
      'traces',
      'workers',
      'ext:ide',
    ])
    expect(mobilePanel).toBe(2)
  })
})
