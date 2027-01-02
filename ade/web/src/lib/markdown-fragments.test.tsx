// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Markdown } from './markdown'
import { fragmentTarget, rehypeHeadingIds } from './markdown-fragments'

let host: HTMLElement
let root: Root
const reached: Element[] = []

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  reached.length = 0
  Element.prototype.scrollIntoView = function () {
    reached.push(this)
  }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView')
  vi.unstubAllGlobals()
})

const show = (...texts: string[]) =>
  act(() =>
    root.render(
      texts.map((text) => (
        <section key={text}>
          <Markdown>{text}</Markdown>
        </section>
      )),
    ),
  )
/** Clicks the link, and says whether the browser would have followed it. */
const click = (link: Element | null | undefined, keys: MouseEventInit = {}) => {
  const event = new MouseEvent('click', {
    bubbles: true,
    cancelable: true,
    ...keys,
  })
  act(() => link?.dispatchEvent(event))
  return !event.defaultPrevented
}

it('leads from a footnote to its note and back, in its own reply', () => {
  const note = (words: string) =>
    `${words}[^größe]\n\n[^größe]: The note of ${words}.`
  show(note('first'), note('second'))
  const second = host.children[1]
  const mark = second.querySelector('a[data-footnote-ref]')
  expect(mark?.getAttribute('target')).toBeNull()
  expect(click(mark)).toBe(false)
  expect(reached[0].textContent).toContain('The note of second.')
  expect(document.activeElement).toBe(reached[0])
  expect(click(second.querySelector('a[data-footnote-backref]'))).toBe(false)
  expect(reached[1]).toBe(mark)
  expect(window.location.hash).toBe('')
})

it.each([
  ['## Set it up!', '#set-it-up'],
  ['## `npm test` für 2_a', '#npm-test-f%C3%BCr-2_a'],
  ['# Same\n\n# Same', '#same-1'],
  ['## user-content-x', '#user-content-x'],
])('leads to the heading %j by %s', (heading, href) => {
  show(`[there](${href})\n\n${heading}`)
  expect(click(host.querySelector('a'))).toBe(false)
  expect(reached).toEqual([Array.from(host.querySelectorAll('h1, h2')).at(-1)])
})

it('leads to the note, not to a heading that is called like it', () => {
  show('x[^a]\n\n[^a]: The note.\n\n# user-content-fn-a')
  expect(click(host.querySelector('a[data-footnote-ref]'))).toBe(false)
  expect(reached[0].textContent).toContain('The note.')
})

it('counts headings of one name in no time, however many', () => {
  const headings = Array.from({ length: 4000 }, () => ({
    type: 'element',
    tagName: 'h2',
    children: [{ type: 'text', value: 'Again' }],
    properties: {} as Record<string, unknown>,
  }))
  const start = performance.now()
  rehypeHeadingIds()({ type: 'root', children: headings })
  expect(performance.now() - start).toBeLessThan(300)
  expect(headings[0].properties.id).toBe('user-content-again')
  expect(headings[3999].properties.id).toBe('user-content-again-3999')
})

it('stays in its text when another one is drawn inside it', () => {
  act(() =>
    root.render(
      <div data-markdown="">
        <Markdown>{'# Same'}</Markdown>
        <a href="#same">there</a>
        <h1 id="user-content-same">Same</h1>
      </div>,
    ),
  )
  const link = host.querySelector<HTMLElement>('a')
  expect(link && fragmentTarget(link, '#same')).toBe(
    host.querySelectorAll('h1')[1],
  )
})

it('goes nowhere when the text has no such place', () => {
  show('[there](#nowhere) and [bad](#%)', '# Nowhere')
  for (const link of host.querySelectorAll('a')) expect(click(link)).toBe(false)
  expect(reached).toEqual([])
})

it('leaves other links, and a click for a new tab, to the browser', () => {
  show('[out](https://example.com/#a) [in](#a)\n\n# A')
  const [out, inside] = host.querySelectorAll('a')
  expect(out.target).toBe('_blank')
  expect(click(inside, { ctrlKey: true })).toBe(true)
  expect(reached).toEqual([])
})
