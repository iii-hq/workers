// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { applyThemePreference } from '@/hooks/use-theme'
import { usePrintChat } from './use-print-chat'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

function Chat({ id, rows = true }: { id: string; rows?: boolean }) {
  const ref = useRef<HTMLDivElement>(null)
  const printing = usePrintChat(ref, rows)
  return (
    <section data-chat-session-id={id}>
      {rows ? (
        <div ref={ref} data-message-list="">
          {printing ? 'every row' : 'some rows'}
        </div>
      ) : null}
      <textarea />
    </section>
  )
}

let host: HTMLElement
let root: ReturnType<typeof createRoot>
const show = (page: React.ReactNode) => act(async () => root.render(page))
const find = (selector: string) => host.querySelector<HTMLElement>(selector)
const use = (selector: string) =>
  act(() => {
    find(selector)?.dispatchEvent(new Event('pointerdown', { bubbles: true }))
  })
const fire = (type: string) => act(() => window.dispatchEvent(new Event(type)))
/** The chats that are printed, by what they draw. */
const printed = () => {
  fire('beforeprint')
  const ids = Array.from(
    host.querySelectorAll<HTMLElement>('[data-chat-session-id]'),
  )
    .filter((chat) => chat.textContent === 'every row')
    .map((chat) => chat.dataset.chatSessionId)
  expect(host.querySelectorAll('[data-print-list]')).toHaveLength(ids.length)
  fire('afterprint')
  expect(host.textContent).not.toContain('every row')
  return ids
}

beforeEach(async () => {
  // jsdom has no layout: seen is what isn't in a tab behind another one.
  Element.prototype.checkVisibility = function () {
    return this.closest('.invisible') === null
  }
  applyThemePreference('dark')
  host = document.body.appendChild(document.createElement('main'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  localStorage.clear()
  Reflect.deleteProperty(Element.prototype, 'checkVisibility')
})

const TWO = (
  <>
    <div data-workspace-pane-id="1">
      <Chat id="a" />
    </div>
    <div data-workspace-pane-id="2">
      <Chat id="b" />
    </div>
  </>
)

it('draws every row before the browser takes its picture', async () => {
  await show(<Chat id="a" />)
  // The browser prints when the last listener has returned.
  let then: string | undefined
  window.addEventListener(
    'beforeprint',
    () => {
      then = find('[data-message-list]')?.textContent ?? undefined
    },
    { once: true },
  )
  window.dispatchEvent(new Event('beforeprint'))
  expect(then).toBe('every row')
  fire('afterprint')
})

it('prints the chat used last', async () => {
  await show(TWO)
  use('[data-chat-session-id="b"] textarea')
  expect(printed()).toEqual(['b'])
  use('[data-workspace-pane-id="1"]')
  expect(printed()).toEqual(['a'])
})

it('knows the chat somebody wrote in before it had a message', async () => {
  const page = (rows: boolean) => (
    <>
      <Chat id="a" />
      <Chat id="b" rows={rows} />
    </>
  )
  await show(page(false))
  use('[data-chat-session-id="a"] textarea')
  act(() => find('[data-chat-session-id="b"] textarea')?.focus())
  await show(page(true))
  expect(printed()).toEqual(['b'])
})

it('stays with the chat used last when something in no pane is clicked', async () => {
  const page = (approve: boolean) => (
    <>
      <nav>A sidebar</nav>
      <Chat id="a" />
      <Chat id="b" />
      {approve ? <button type="button">Copy</button> : null}
    </>
  )
  await show(page(true))
  use('[data-chat-session-id="b"] textarea')
  use('nav')
  expect(printed()).toEqual(['b'])
  use('button')
  await show(page(false))
  expect(printed()).toEqual(['b'])
})

it('prints a side chat that is in a dialog, as on a phone', async () => {
  await show(
    <>
      <Chat id="a" />
      <div role="dialog">
        <Chat id="side" />
      </div>
    </>,
  )
  // Only opened, nothing in it touched yet.
  use('[data-chat-session-id="a"] textarea')
  expect(printed()).toEqual(['side'])
})

it('leaves a page beside the chat, or over it, to the browser', async () => {
  await show(
    <>
      <div data-workspace-pane-id="1">
        <Chat id="a" />
      </div>
      <div data-workspace-pane-id="2" id="traces" />
    </>,
  )
  use('#traces')
  expect(printed()).toEqual([])
  await show(
    <>
      <div data-workspace-pane-id="1">
        <Chat id="a" />
      </div>
      <div role="dialog" />
    </>,
  )
  use('[data-chat-session-id="a"] textarea')
  expect(printed()).toEqual([])
})

it.each([
  ['a popover', { 'data-slot': 'popover-content' }],
  ["a worker's popover", { popover: 'auto' as const }],
  ['the card of the tour', { 'aria-modal': false }],
])('is not held up by %s', async (_, floats) => {
  await show(
    <>
      <Chat id="a" />
      <div role="dialog" {...floats} />
    </>,
  )
  expect(printed()).toEqual(['a'])
})

it('prints the side chat whose header was used last', async () => {
  await show(
    <div data-workspace-pane-id="1">
      <Chat id="a" />
      <aside>
        <header>
          <div data-side-chat-header="">
            <button type="button">Back</button>
          </div>
        </header>
        <div data-side-chat-view="side">
          <Chat id="side" />
        </div>
      </aside>
    </div>,
  )
  use('[data-side-chat-header] button')
  expect(printed()).toEqual(['side'])
  use('[data-chat-session-id="a"] textarea')
  expect(printed()).toEqual(['a'])
})

it('never prints a chat in a tab behind another one', async () => {
  const page = (front: 'a' | 'b') => (
    <div data-workspace-pane-id="1">
      {(['a', 'b'] as const).map((id) => (
        <div key={id} className={id === front ? '' : 'invisible'}>
          <Chat id={id} />
        </div>
      ))}
    </div>
  )
  await show(page('a'))
  use('[data-chat-session-id="a"] textarea')
  await show(page('b'))
  expect(printed()).toEqual(['b'])
  await show(
    <div data-workspace-pane-id="1">
      <div className="invisible">
        <Chat id="a" />
      </div>
      <div id="traces" />
    </div>,
  )
  use('#traces')
  expect(printed()).toEqual([])
})

it('is light on paper, and leaves the page as it was', async () => {
  await show(<Chat id="a" />)
  const before = document.documentElement.outerHTML
  fire('beforeprint')
  const { dataset, style } = document.documentElement
  expect([dataset.theme, style.colorScheme]).toEqual(['light', 'light'])
  expect(host.dataset.printWay).toBe('')
  fire('afterprint')
  expect(document.documentElement.outerHTML).toBe(before)
})

it('gives back a theme that the browser could not store', async () => {
  await show(<Chat id="a" />)
  const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('full')
  })
  applyThemePreference('light')
  fire('beforeprint')
  fire('afterprint')
  expect(document.documentElement.dataset.theme).toBe('light')
  full.mockRestore()
  // Stored again, that one counts.
  applyThemePreference('dark')
  fire('beforeprint')
  fire('afterprint')
  expect(document.documentElement.dataset.theme).toBe('dark')
})

it('lets go of a chat that is emptied while it prints', async () => {
  await show(<Chat id="a" />)
  fire('beforeprint')
  await show(<Chat id="a" rows={false} />)
  expect(document.documentElement.dataset.theme).toBe('dark')
  await show(<Chat id="a" />)
  fire('afterprint')
  expect(find('[data-message-list]')?.textContent).toBe('some rows')
})
