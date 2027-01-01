// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { RulerLabels } from '../../../../../packages/traces-ui/src/components/timeline/RulerLabels'

afterEach(() => vi.unstubAllGlobals())

it('hides its times with the tab they are in', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  const tab = document.body.appendChild(document.createElement('div'))
  const root = createRoot(tab)
  await act(async () =>
    root.render(
      <RulerLabels ticks={[0, 1_000]} timeBase={0} pxPerMs={1} nowX={5_000} />,
    ),
  )
  const seen = () =>
    [...tab.querySelectorAll('span')].map(
      (label) => getComputedStyle(label).visibility,
    )
  expect(seen()).toEqual(['visible', 'visible'])
  tab.style.visibility = 'hidden'
  expect(seen()).toEqual(['hidden', 'hidden'])
  await act(async () => root.unmount())
  tab.remove()
})
