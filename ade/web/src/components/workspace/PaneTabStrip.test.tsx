// @vitest-environment jsdom
import { Code, Globe, Traces } from '@iii-workers/icons'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { PaneTabStrip, type PaneTabView } from './PaneTabStrip'

const TABS: PaneTabView[] = [
  { id: 'a', label: 'traces', icon: Traces },
  { id: 'b', label: 'IDE', icon: Code },
  { id: 'c', label: 'Browser', icon: Globe },
]

let root: Root
let host: HTMLDivElement
const onActivate = vi.fn()
const onClose = vi.fn()
const onMove = vi.fn()

function render(activeId = 'b') {
  act(() =>
    root.render(
      <TooltipProvider>
        <PaneTabStrip
          tabs={TABS}
          activeId={activeId}
          onActivate={onActivate}
          onClose={onClose}
          onMove={onMove}
        />
      </TooltipProvider>,
    ),
  )
}

const tab = (id: string) =>
  host.querySelector<HTMLElement>(`[data-pane-tab-id="${id}"]`) as HTMLElement

function key(target: HTMLElement, init: KeyboardEventInit) {
  act(() => {
    target.dispatchEvent(
      new KeyboardEvent('keydown', { bubbles: true, ...init }),
    )
  })
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

describe('PaneTabStrip', () => {
  it('is a tablist with the tab on show selected and the only tab stop', () => {
    render()
    expect(
      host.querySelector('[role="tablist"]')?.getAttribute('aria-label'),
    ).toBe('Panel tabs')
    expect(tab('b').getAttribute('aria-selected')).toBe('true')
    expect(tab('a').getAttribute('aria-selected')).toBe('false')
    expect(tab('b').tabIndex).toBe(0)
    expect(tab('a').tabIndex).toBe(-1)
  })

  it('switches on click, Enter, and the arrow keys', () => {
    render()
    act(() => tab('c').click())
    expect(onActivate).toHaveBeenLastCalledWith('c')
    key(tab('a'), { key: 'Enter' })
    expect(onActivate).toHaveBeenLastCalledWith('a')
    key(tab('b'), { key: 'ArrowRight' })
    expect(onActivate).toHaveBeenLastCalledWith('c')
    key(tab('a'), { key: 'ArrowLeft' })
    expect(onActivate).toHaveBeenLastCalledWith('c')
    key(tab('b'), { key: 'Home' })
    expect(onActivate).toHaveBeenLastCalledWith('a')
  })

  it('closes from the close button, a middle click, or Delete', () => {
    render()
    const close = tab('c').querySelector<HTMLButtonElement>(
      'button[aria-label="Close Browser"]',
    )
    act(() => close?.click())
    expect(onClose).toHaveBeenLastCalledWith('c')
    // The close never doubles as activating its tab.
    expect(onActivate).not.toHaveBeenCalled()
    act(() => {
      tab('a').dispatchEvent(
        new MouseEvent('auxclick', { bubbles: true, button: 1 }),
      )
    })
    expect(onClose).toHaveBeenLastCalledWith('a')
    key(tab('b'), { key: 'Delete' })
    expect(onClose).toHaveBeenLastCalledWith('b')
  })

  it('moves a tab with Mod+Shift and the arrows, never past the ends', () => {
    render()
    key(tab('b'), { key: 'ArrowRight', shiftKey: true, ctrlKey: true })
    expect(onMove).toHaveBeenLastCalledWith(1, 2)
    key(tab('a'), { key: 'ArrowLeft', shiftKey: true, metaKey: true })
    expect(onMove).toHaveBeenCalledTimes(1)
    // A modified arrow is a move, never a switch.
    expect(onActivate).not.toHaveBeenCalled()
  })

  it('offers a move only toward an available neighbour', async () => {
    render()
    async function menu(id: string) {
      await act(async () => {
        tab(id).querySelector<HTMLButtonElement>('[data-tab-menu]')?.click()
      })
      return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
    }
    const first = await menu('a')
    expect(first.map((item) => item.textContent)).toEqual(['Move right'])
    await act(async () => first[0].click())
    expect(onMove).toHaveBeenLastCalledWith(0, 1)
    const last = await menu('c')
    expect(last.map((item) => item.textContent)).toEqual(['Move left'])
    await act(async () => last[0].click())
    expect(onMove).toHaveBeenLastCalledWith(2, 1)
    expect(onActivate).not.toHaveBeenCalled()
    const middle = await menu('b')
    expect(middle.map((item) => item.textContent)).toEqual([
      'Move left',
      'Move right',
    ])
  })

  it('names each close after its tab and keeps the label whole for hover', () => {
    render()
    expect(tab('a').title).toBe('traces')
    expect(
      [...host.querySelectorAll('button[aria-label^="Close "]')].map((button) =>
        button.getAttribute('aria-label'),
      ),
    ).toEqual(['Close traces', 'Close IDE', 'Close Browser'])
  })
})
