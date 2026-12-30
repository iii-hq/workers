// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { MAX_PANEL_MS } from '@/lib/appearance-prefs'
import { PageSidebar } from './PageSidebar'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
})

it('slides to the end at the slowest speed a person can choose', () => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  vi.useFakeTimers()
  const host = document.createElement('div')
  document.body.append(host)
  const root = createRoot(host)
  act(() =>
    root.render(
      <TooltipProvider>
        <PageSidebar label="Chats" storageKey="speed" collapsible>
          list
        </PageSidebar>
      </TooltipProvider>,
    ),
  )
  const slides = () => host.innerHTML.includes('var(--panel-duration)')
  act(() => host.querySelector<HTMLElement>('[aria-expanded]')?.click())
  expect(slides()).toBe(true)
  // Whatever moves with it is over with it too, so that 0 leaves nothing.
  const durations = host.innerHTML.match(/\[transition-duration:[^\]]+\]/g)
  expect(durations).toHaveLength(5)
  for (const one of durations ?? []) {
    expect(one).toContain('var(--panel-duration)')
  }
  act(() => void vi.advanceTimersByTime(MAX_PANEL_MS))
  expect(slides()).toBe(true)
  act(() => void vi.advanceTimersByTime(200))
  expect(slides()).toBe(false)
  act(() => root.unmount())
  host.remove()
})
