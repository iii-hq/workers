// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { Markdown, OpensItems } from './markdown'

const open = vi.hoisted(() => vi.fn())
vi.mock('@/lib/open-item', async (original) => ({
  ...(await original<typeof import('@/lib/open-item')>()),
  openItemHere: open,
}))

afterEach(() => vi.unstubAllGlobals())

it('opens a pull request in the console on a plain click, and leaves the rest to the browser', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  const url = 'https://github.com/o/r/pull/9'
  await act(async () =>
    root.render(
      <>
        <Markdown>{`[nine](${url}), [a page](https://o.example), \`${url}\``}</Markdown>
        <OpensItems value={false}>
          <Markdown>{`[nine](${url})`}</Markdown>
        </OpensItems>
      </>,
    ),
  )
  const [link, page, code, onItsPage] = host.querySelectorAll('a')
  /** Whether the browser still follows it. */
  const click = (to: Element, how: MouseEventInit = {}) =>
    to.dispatchEvent(
      new MouseEvent('click', { bubbles: true, cancelable: true, ...how }),
    )
  open.mockReturnValue(true)
  expect(click(link)).toBe(false)
  expect(open.mock.calls).toEqual([[url]])
  expect(link.getAttribute('href')).toBe(url)
  for (const how of [{ metaKey: true }, { ctrlKey: true }, { shiftKey: true }])
    expect(click(link, how)).toBe(true)
  expect(click(page)).toBe(true)
  // On the page of one, another would take its place.
  expect(click(onItsPage)).toBe(true)
  expect(open).toHaveBeenCalledTimes(1)
  expect(click(code)).toBe(false)

  open.mockReturnValue(false)
  expect(click(link)).toBe(true)
  await act(async () => root.unmount())
})
