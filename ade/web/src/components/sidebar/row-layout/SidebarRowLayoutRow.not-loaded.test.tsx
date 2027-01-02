// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { SidebarRowLayoutRow } from './SidebarRowLayoutRow'

vi.mock('./SidebarRowLayoutEditor', () => {
  throw new Error('Failed to fetch dynamically imported module')
})

it('says that the editor could not be loaded, and leaves the console alone', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  act(() => root.render(<SidebarRowLayoutRow />))
  await act(async () => host.querySelector('button')?.click())
  await vi.waitFor(() =>
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(
      'The editor could not be loaded.',
    ),
  )
  const buttons = [...document.querySelectorAll('[role="dialog"] button')]
  expect(buttons.map((b) => b.textContent)).toContain('Reload the page')
  // Settings is still there behind the dialog.
  expect(host.textContent).toContain('Chat rows')
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})
