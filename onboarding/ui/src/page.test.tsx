// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, Activity, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { LearnIiiPage } from './page'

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
      { id: 'next', title: 'Second', body: 'Next', to_close: { screen: 'chat' } },
    ],
  }
  const call = vi.fn(async (id: string) => {
    switch (id) {
      case 'learn-iii::tours::list':
        return { tours: [tour] }
      case 'learn-iii::progress::get':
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
    expect([handlers, observers]).toEqual([1, 1])
    await show('hidden')
    expect([handlers, observers]).toEqual([0, 0])
    await show('visible')
    expect(container.querySelector('.learn-row')?.getAttribute('aria-expanded')).toBe('true')
    expect([handlers, observers]).toEqual([1, 1])
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})
