// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { WorkspacePanes } from '@/App'
import type { UseWorkspaceTabsReturn } from '@/hooks/use-workspace-tabs'
import { withPaneTabDropped } from '@/lib/pane-tab-drop'
import type { WorkspaceTab } from '@/lib/workspace-tabs'

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({ conversations: [] }),
}))
vi.mock('@/components/chat/ChatPanel', () => ({}))
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({}))
vi.mock('@/components/PaletteHost', () => ({}))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({}))
vi.mock('@/components/workspace/pane-controls', async (original) => ({
  ...(await original<typeof import('@/components/workspace/pane-controls')>()),
  EdgeAddZone: () => null,
}))
vi.mock('@/pages/Configuration', () => ({}))
vi.mock('@/pages/Workers', () => ({}))
vi.mock('@/pages/TracesV2', () => ({}))
vi.mock('@/pages/Ext', () => ({
  ExtPage: ({ paneId, visible }: { paneId: string; visible: boolean }) => (
    <input data-page={paneId} data-visible={String(visible)} />
  ),
}))

let root: Root
let host: HTMLDivElement
const resizeColumns = vi.fn()
const resizeRows = vi.fn()
const dropPaneTab = vi.fn()
const requestClose = vi.fn()
const scrollTo = HTMLElement.prototype.scrollTo
const flat: WorkspaceTab = {
  id: 'w',
  screens: ['ext:a', 'ext:b', 'ext:c'],
  paneIds: ['a', 'b', 'c'],
  sizes: [0.5, 0.25, 0.25],
}
const stacked = withPaneTabDropped(
  flat,
  { paneId: 'c', tabId: 'c' },
  { paneId: 'b', kind: 'above' },
  'unused',
)
let phone = false

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) =>
    Object.assign(new EventTarget(), {
      matches:
        query.includes('reduced-motion') ||
        (query === '(width < 40rem)' ? phone : !phone),
    }),
  )
  HTMLElement.prototype.scrollTo = vi.fn()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  phone = false
  HTMLElement.prototype.scrollTo = scrollTo
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})
async function show(activeTab: WorkspaceTab, index = 0) {
  const workspace = {
    activeTab,
    activeTabId: 'w',
    tabs: [activeTab],
    resizeColumns,
    resizeRows,
    dropPaneTab,
  } as unknown as UseWorkspaceTabsReturn
  await act(async () =>
    root.render(
      <WorkspacePanes
        workspace={workspace}
        commandsRef={{ current: null }}
        mobilePanelIndex={index}
        onMobilePanelIndexChange={vi.fn()}
        onPaneInteraction={vi.fn()}
        onRequestClosePanes={vi.fn()}
        onRequestClosePaneTab={requestClose}
      />,
    ),
  )
}
function element(selector: string) {
  const el = host.querySelector<HTMLElement>(selector)
  if (!el) throw new Error(`Missing ${selector}`)
  return el
}
function page(id: string) {
  return element(`[data-page="${id}"]`) as HTMLInputElement
}
const widths = () =>
  host.querySelectorAll('[role="separator"][aria-orientation="vertical"]')

it('keeps every page mounted, including its unsaved input, when a grip stacks and unstacks it', async () => {
  await show(flat)
  const pages = ['a', 'b', 'c'].map(page)
  pages[2].value = 'draft'
  pages[2].focus()
  expect(widths()).toHaveLength(2)
  await show(stacked)
  expect(widths()).toHaveLength(1)
  expect(host.querySelector('.workspace-pane-grid')).toBeTruthy()
  for (const [index, id] of ['a', 'b', 'c'].entries())
    expect(page(id)).toBe(pages[index])
  expect(page('c').value).toBe('draft')
  expect(document.activeElement).toBe(pages[2])
  const unstacked = withPaneTabDropped(
    stacked,
    { paneId: 'c', tabId: 'c' },
    { paneId: 'b', kind: 'right' },
    'unused',
  )
  await show(unstacked)
  expect(host.querySelector('.workspace-pane-grid')).toBeNull()
  expect(widths()).toHaveLength(2)
  for (const [index, id] of ['a', 'b', 'c'].entries())
    expect(page(id)).toBe(pages[index])
  expect(page('c').value).toBe('draft')
  expect(document.activeElement).toBe(pages[2])
})

it('mounts one track per visible column and resizes all of its rows', async () => {
  await show(stacked)
  const divider = element('[role="separator"][aria-orientation="vertical"]')
  await act(async () => {
    divider.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }),
    )
  })
  const [, sizes] = resizeColumns.mock.calls[0]
  expect(sizes[0]).toBeCloseTo(2 / 3 + 0.02)
  expect(sizes[1]).toBeCloseTo(sizes[2])
  expect(sizes.reduce((a: number, b: number) => a + b, 0)).toBeCloseTo(1)
})
it('keeps the phone on one flat slot in visual order, with no grid styles', async () => {
  phone = true
  await show(stacked, 2)
  expect(host.querySelector('.workspace-pane-grid')).toBeNull()
  expect(
    [...host.querySelectorAll('input')].map((el) => el.dataset.page),
  ).toEqual(['a', 'c', 'b'])
  expect(page('b').dataset.visible).toBe('true')
  expect(page('c').dataset.visible).toBe('false')
  await show(stacked, 1)
  expect(page('c').dataset.visible).toBe('true')
  expect(page('b').dataset.visible).toBe('false')
})

it('changes height by Y, commits once on release and cancels on capture loss', async () => {
  await show(stacked)
  const handle = element('[aria-orientation="horizontal"]')
  const below = element('[data-workspace-pane-id="b"]')
  vi.spyOn(below, 'getBoundingClientRect').mockReturnValue(
    new DOMRect(0, 0, 400, 250),
  )
  handle.setPointerCapture = vi.fn()
  async function pointer(type: string, clientY: number) {
    await act(async () => {
      handle.dispatchEvent(
        Object.assign(new MouseEvent(type, { clientY, bubbles: true }), {
          pointerId: 1,
        }),
      )
    })
  }
  await pointer('pointerdown', 100)
  await pointer('pointermove', 150)
  expect(handle.getAttribute('aria-valuenow')).toBe('60')
  expect(resizeRows).not.toHaveBeenCalled()
  await pointer('lostpointercapture', 150)
  expect(resizeRows).not.toHaveBeenCalled()
  expect(handle.getAttribute('aria-valuenow')).toBe('50')
  await pointer('pointerdown', 100)
  await pointer('pointermove', 150)
  await pointer('pointerup', 150)
  await pointer('lostpointercapture', 150)
  expect(resizeRows).toHaveBeenCalledTimes(1)
  expect(resizeRows).toHaveBeenCalledWith('w', {
    ids: ['c', 'b'],
    heights: [0.6, 0.4],
  })
  await act(async () => {
    handle.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }),
    )
  })
  expect(resizeRows).toHaveBeenLastCalledWith('w', {
    ids: ['c', 'b'],
    heights: [0.52, 0.48],
  })
  await act(async () => {
    handle.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
    )
  })
  expect(resizeRows).toHaveBeenLastCalledWith('w', {
    ids: ['c', 'b'],
    heights: [0.5, 0.5],
  })
  expect(resizeColumns).not.toHaveBeenCalled()
})

async function dragOver(el: HTMLElement, type: string, y: number) {
  const event = Object.assign(
    new MouseEvent(type, {
      clientX: 200,
      clientY: y,
      bubbles: true,
      cancelable: true,
    }),
    { dataTransfer: { setDragImage: vi.fn(), setData: vi.fn() } },
  )
  await act(async () => {
    el.dispatchEvent(event)
  })
}

it.each([
  ['above', 20],
  ['below', 580],
] as const)(
  'previews and commits a grip drop %s another pane',
  async (kind, y) => {
    await show(flat)
    const pane = element('[data-workspace-pane-id="b"]')
    vi.spyOn(pane, 'getBoundingClientRect').mockReturnValue(
      new DOMRect(0, 0, 400, 600),
    )
    await dragOver(element('[aria-label="reorder panel 3"]'), 'dragstart', 1)
    await dragOver(pane, 'dragover', y)
    expect(
      pane.querySelector('[data-tab-drop]')?.getAttribute('data-tab-drop'),
    ).toBe(kind)
    expect(dropPaneTab).not.toHaveBeenCalled()
    await dragOver(pane, 'drop', y)
    expect(dropPaneTab).toHaveBeenCalledWith(
      'w',
      { paneId: 'c', tabId: 'c' },
      { paneId: 'b', kind },
    )
  },
)

it('allows Move below on touch and asks before remounting an unsaved page', async () => {
  phone = true
  const tab = {
    ...flat,
    paneTabs: {
      a: [
        { id: 'a', screen: 'ext:a' },
        { id: 'notes', screen: 'ext:notes' },
      ],
    },
  }
  await show(tab)
  const { setPaneDirty } = await import('@/lib/workspace-guards')
  setPaneDirty('w', 'a', 'draft')
  try {
    await act(async () =>
      element('[role="tab"][data-pane-tab-id="a"] [data-tab-menu]').click(),
    )
    const move = [
      ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
    ].find((el) => el.textContent === 'Move to a new pane below')
    expect(move).toBeDefined()
    await act(async () => move?.click())
    expect(dropPaneTab).not.toHaveBeenCalled()
    expect(requestClose).toHaveBeenCalledWith(
      'w',
      'a',
      expect.any(Function),
      true,
    )
    requestClose.mock.calls[0][2]()
    expect(dropPaneTab).toHaveBeenCalledWith(
      'w',
      { paneId: 'a', tabId: 'a' },
      { paneId: 'a', kind: 'below' },
    )
  } finally {
    setPaneDirty('w', 'a', false)
  }
})
