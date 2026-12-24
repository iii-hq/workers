// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { OlderConversations } from '@/hooks/use-older-conversations'
import { OlderChats } from './OlderChats'

let host: HTMLDivElement
let root: Root
const load = vi.fn()

function render(shown: number, state: Partial<OlderConversations> = {}) {
  act(() =>
    root.render(
      <OlderChats
        older={{
          hasMore: true,
          loading: false,
          failed: false,
          load,
          read: vi.fn(),
          unread: [],
          readingUnread: false,
          readUnread: vi.fn(),
          ...state,
        }}
        shown={shown}
        scrollRef={{ current: host }}
      />,
    ),
  )
}

/** A page comes in and leaves the list with `shown` chats. */
function pageArrives(shown: number, state: Partial<OlderConversations> = {}) {
  render(shown, { loading: true })
  render(shown, state)
}

let contentResized: () => void

/** The list is `height` tall in a 400px pane, scrolled to `top`; when its
 *  height changed, the browser says so before it tells of the scroll. */
function scrollTo(top: number, height: number) {
  const resized = host.scrollHeight !== height
  Object.defineProperty(host, 'clientHeight', {
    value: 400,
    configurable: true,
  })
  Object.defineProperty(host, 'scrollHeight', {
    value: height,
    configurable: true,
  })
  host.scrollTop = top
  if (resized) act(() => contentResized())
  act(() => {
    host.dispatchEvent(new Event('scroll'))
  })
}
const press = () => act(() => host.querySelector('button')?.click())

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(listener: () => void) {
        contentResized = listener
      }
      observe() {}
      disconnect() {}
    },
  )
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  load.mockReset()
  vi.unstubAllGlobals()
})

it('reads the next page when its end is scrolled close', () => {
  render(200)
  scrollTo(0, 7_000)
  scrollTo(1_000, 7_000)
  expect(load).not.toHaveBeenCalled()
  scrollTo(6_100, 7_000)
  expect(load).toHaveBeenCalledTimes(1)
})

it('reads nothing by itself when a row comes in above the view', () => {
  render(200)
  scrollTo(6_100, 7_000)
  scrollTo(6_133, 7_033)
  expect(load).not.toHaveBeenCalled()
  scrollTo(6_140, 7_033)
  expect(load).toHaveBeenCalledTimes(1)
})

it('reads nothing by itself when the list gets shorter', () => {
  render(200)
  scrollTo(3_000, 7_000)
  // Groups folded, or projects came in: the end is in view, unasked.
  scrollTo(0, 300)
  expect(load).not.toHaveBeenCalled()
  press()
  expect(load).toHaveBeenCalledTimes(1)
})

it('reads on past a page that brought nothing to show, then stops', () => {
  render(200)
  press()
  pageArrives(200)
  expect(load).toHaveBeenCalledTimes(2)
  pageArrives(260)
  expect(load).toHaveBeenCalledTimes(2)
})

it('does not go on by itself after a failure', () => {
  render(200)
  press()
  pageArrives(200, { failed: true })
  expect(load).toHaveBeenCalledTimes(1)
  expect(host.textContent).toContain('Couldn’t load older chats. Try again')
})

it('is gone once every chat is listed', () => {
  render(200, { hasMore: false })
  expect(host.textContent).toBe('')
})

it('keeps the keyboard where it was when the last page is in', () => {
  render(200)
  host.querySelector('button')?.focus()
  press()
  pageArrives(210, { hasMore: false })
  expect(document.activeElement?.textContent).toBe('No older chats')
  press()
  expect(load).toHaveBeenCalledTimes(1)
})
