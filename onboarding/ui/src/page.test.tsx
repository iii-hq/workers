// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { TourOverlay } from './overlay'
import { LearnIiiPage } from './page'
import { showSpotlight } from './spotlight'
import { closeTour, showTour } from './visibility'

vi.mock('./spotlight', () => ({
  showSpotlight: vi.fn(),
  hideSpotlight: vi.fn(),
  disposeSpotlight: vi.fn(),
  onSpotlightMove: () => () => {},
}))

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    Button: ({ children, disabled, onClick }: ButtonHTMLAttributes<HTMLButtonElement>) => (
      <button type="button" disabled={disabled} onClick={onClick}>
        {children}
      </button>
    ),
    PageHeader: box,
    PageMain: box,
    PageShell: box,
    Skeleton: box,
    StatusPanel: ({ action }: { action: ReactNode }) => <>{action}</>,
    uiClasses: {},
  }
})

it('keeps an earlier step open and rebinds its workspace observer once', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const tour = {
    id: 'tour',
    title: 'Tour',
    steps: [
      { id: 'intro', title: 'First', body: 'Start', to_open: { screen: 'chat', anchors: [] } },
      {
        id: 'next',
        title: 'Second',
        body: 'Next',
        to_close: { screen: 'chat' },
        condition: { function_id: 'example::done', label: 'Example' },
      },
    ],
  }
  let unavailable = false
  const call = vi.fn(async (id: string) => {
    switch (id) {
      case 'learn-iii::tours::list':
        return { tours: [tour] }
      case 'learn-iii::progress::get':
        if (unavailable) throw new Error('Unavailable')
        return { tours: { tour: { steps: { intro: { status: 'complete', at: 1 } } } } }
      case 'learn-iii::tours::get':
        return { tour }
      case 'ade::workspace::list':
        return { tabs: [] }
      case 'ade::workspace::close':
        return {}
      default:
        throw new Error(id)
    }
  })
  let observers = 0
  let handlers = 0
  const host = {
    iii: {
      call,
      on: () => {
        handlers++
        return () => handlers--
      },
      observe: () => {
        observers++
        return () => observers--
      },
    },
  } as unknown as Host
  const show = (mode: 'hidden' | 'visible') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <LearnIiiPage host={host} panelSide="left" tabId="one" />
        </Activity>,
      )
    })
  try {
    await show('visible')
    await show('hidden')
    await show('visible')
    expect(call.mock.calls.filter(([id]) => id === 'ade::workspace::close')).toHaveLength(1)
    await act(async () => container.querySelector<HTMLButtonElement>('.learn-row')?.click())
    expect([handlers, observers]).toEqual([2, 2])
    await show('hidden')
    expect([handlers, observers]).toEqual([0, 0])
    unavailable = true
    await show('visible')
    expect(observers).toBe(1)
    const retry = [...container.querySelectorAll('button')].find((button) => button.textContent === 'Retry')!
    unavailable = false
    await act(async () => retry.click())
    expect(container.querySelector('.learn-row')?.getAttribute('aria-expanded')).toBe('true')
    expect([handlers, observers]).toEqual([2, 2])
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('waits for the current layout before pointing the overlay at a screen', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    disconnect() {}
  })
  vi.stubGlobal('requestAnimationFrame', () => 1)
  vi.stubGlobal('cancelAnimationFrame', vi.fn())
  const root = createRoot(document.createElement('div'))
  const step = {
    id: 'traces',
    title: 'Traces',
    body: 'Open traces',
    anchors: ['.screen'],
    to_open: { screen: 'traces', anchors: ['.open'] },
  }
  let finish!: (layout: { tabs: string[] }) => void
  const layout = new Promise<{ tabs: string[] }>((resolve) => {
    finish = resolve
  })
  const call = async (id: string) => {
    if (id === 'learn-iii::tours::list') return { tours: [{ id: 'tour' }] }
    if (id === 'learn-iii::progress::get') return { tours: {} }
    if (id === 'learn-iii::tours::get') return { tour: { id: 'tour', steps: [step] } }
    if (id === 'ade::workspace::list') return layout
    throw new Error(id)
  }
  const host = { iii: { call, on: () => () => {}, observe: () => () => {} } } as unknown as Host
  try {
    vi.mocked(showSpotlight).mockClear()
    showTour()
    await act(async () => root.render(<TourOverlay host={host} />))
    expect(showSpotlight).not.toHaveBeenCalled()
    await act(async () => finish({ tabs: [] }))
    expect(showSpotlight).toHaveBeenCalledWith(['.open'], '1 · Traces')
  } finally {
    act(() => root.unmount())
    closeTour()
    vi.unstubAllGlobals()
  }
})
