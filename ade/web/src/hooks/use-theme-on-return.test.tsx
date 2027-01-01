// @vitest-environment jsdom
import { Activity, act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { useTheme } from './use-theme'

afterEach(() => {
  delete document.documentElement.dataset.theme
  vi.unstubAllGlobals()
})

it('has the theme that was chosen while its workspace was out of sight', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  document.documentElement.dataset.theme = 'light'
  let theme = ''
  function Diff() {
    theme = useTheme()[0]
    return null
  }
  const root = createRoot(document.createElement('div'))
  const show = (shown: boolean) =>
    act(async () =>
      root.render(
        <Activity mode={shown ? 'visible' : 'hidden'}>
          <Diff />
        </Activity>,
      ),
    )
  await show(true)
  expect(theme).toBe('light')
  await show(false)
  document.documentElement.dataset.theme = 'dark'
  await show(true)
  expect(theme).toBe('dark')
  await act(async () => root.unmount())
})
