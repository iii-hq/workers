// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { Markdown } from './markdown'

it('marks a whole piece of inline code with a double click', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  await act(() =>
    root.render(<Markdown>{'Run `git switch -c a/b-c.d` now.'}</Markdown>),
  )
  const doubleClick = (selector: string) =>
    host
      .querySelector(selector)
      ?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
  doubleClick('p')
  expect(document.getSelection()?.toString()).toBe('')
  doubleClick('code')
  expect(document.getSelection()?.toString()).toBe('git switch -c a/b-c.d')
  await act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})
