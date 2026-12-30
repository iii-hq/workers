// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useCopyChat } from './use-copy-chat'
import { usePrintChat } from './use-print-chat'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

function Chat({ id }: { id: string }) {
  const list = useRef<HTMLElement>(null)
  const content = useRef<HTMLDivElement>(null)
  usePrintChat(list, true)
  const copying = useCopyChat(list, content, true)
  return (
    <div data-chat-session-id={id}>
      <section ref={list} data-message-list="">
        <div ref={content} className="chat-message-stack">
          {copying ? <p data-message-row="1">first, </p> : null}
          <p data-message-row="2">middle, </p>
          <p data-message-row="3">{`last of ${id}.`}</p>
        </div>
      </section>
    </div>
  )
}

let host: HTMLElement
let root: ReturnType<typeof createRoot>
const show = (page: React.ReactNode) => act(async () => root.render(page))
const use = (selector: string) =>
  act(() => {
    host
      .querySelector(selector)
      ?.dispatchEvent(new Event('pointerdown', { bubbles: true }))
  })
const row = (id: string, key: number) =>
  host.querySelector(
    `[data-chat-session-id="${id}"] [data-message-row="${key}"]`,
  )?.firstChild as Node
/** As a browser does it: from the first text on the page to the last. */
const selectAll = () => {
  const texts = document.createTreeWalker(host, NodeFilter.SHOW_TEXT)
  const first = texts.nextNode() as Text
  let last = first
  while (texts.nextNode()) last = texts.currentNode as Text
  document.getSelection()?.setBaseAndExtent(first, 0, last, last.length)
}
/** What the browser would put on the clipboard: it reads the selection once
 *  the event has returned. */
const copied = (target: Element = document.body) => {
  let text: string | undefined
  act(() => {
    target.dispatchEvent(new Event('copy', { bubbles: true, cancelable: true }))
    text = document.getSelection()?.toString()
  })
  act(() => vi.runAllTimers())
  expect(host.textContent).not.toContain('first')
  return text
}

beforeEach(() => {
  vi.useFakeTimers()
  Element.prototype.checkVisibility = () => true
  host = document.body.appendChild(document.createElement('main'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.useRealTimers()
  Reflect.deleteProperty(Element.prototype, 'checkVisibility')
})

const TWO = (
  <>
    <nav>A sidebar</nav>
    <Chat id="a" />
    <Chat id="b" />
    <div data-workspace-pane-id="1">Traces</div>
  </>
)

it('copies the whole chat used last, and nothing around it', async () => {
  await show(TWO)
  use('[data-chat-session-id="b"]')
  selectAll()
  expect(copied()).toBe('first, middle, last of b.')
  // The chat stays selected: once more gives the same.
  expect(copied()).toBe('first, middle, last of b.')
})

it('leaves a part of the chat as it was selected', async () => {
  await show(TWO)
  use('[data-chat-session-id="a"]')
  const page = document.getSelection() as Selection
  const last = row('a', 3)
  // Backwards inside it; all that is drawn, as after a drag down to the end;
  // and from the sidebar into it.
  for (const [ends, text] of [
    [[last, 4, row('a', 2), 1], 'iddle, last'],
    [[row('a', 2), 0, last, 10], 'middle, last of a.'],
    [
      [host.querySelector('nav')?.firstChild, 2, last, 4],
      'sidebarmiddle, last',
    ],
  ] as [[Node, number, Node, number], string][]) {
    page.setBaseAndExtent(...ends)
    expect(copied()).toBe(text)
    expect([
      page.anchorNode,
      page.anchorOffset,
      page.focusNode,
      page.focusOffset,
    ]).toEqual(ends)
  }
})

it('leaves a field to itself', async () => {
  await show(
    <>
      {TWO}
      <textarea />
    </>,
  )
  use('[data-chat-session-id="a"]')
  selectAll()
  expect(copied(host.querySelector('textarea') as Element)).toContain(
    'A sidebar',
  )
})

it('leaves everything to the browser when a page beside the chat was used last', async () => {
  await show(TWO)
  use('[data-workspace-pane-id]')
  selectAll()
  expect(copied()).toBe('A sidebarmiddle, last of a.middle, last of b.Traces')
})

it('stays away from a copy that somebody else answers', async () => {
  await show(TWO)
  use('[data-chat-session-id="a"]')
  selectAll()
  document.body.addEventListener('copy', (event) => event.preventDefault(), {
    once: true,
  })
  expect(copied()).toContain('A sidebar')
})
