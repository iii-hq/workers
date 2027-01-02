// @vitest-environment jsdom
import { act, useLayoutEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { FoldedText, LetGoOfEndContext, openFoldOver } from './FoldedText'

let list: HTMLElement
let root: Root
let height: number
const letGo = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  letGo.mockReset()
  // jsdom lays nothing out.
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(
    () => height,
  )
  list = document.body.appendChild(document.createElement('section'))
  list.dataset.messageList = ''
  list.scrollBy = vi.fn()
  root = createRoot(list)
})
afterEach(async () => {
  await act(() => root.unmount())
  list.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const draw = (px: number) => {
  height = px
  return act(() =>
    root.render(
      <LetGoOfEndContext value={letGo}>
        <FoldedText>A long text</FoldedText>
      </LetGoOfEndContext>,
    ),
  )
}
const fold = () => list.querySelector('.chat-user-fold') as HTMLElement
const folded = () => fold().hasAttribute('data-folded')
const button = () => list.querySelector('button')

it('folds only when at least as much is hidden as shown', async () => {
  await draw(351)
  expect(folded()).toBe(false)
  expect(button()).toBeNull()
  await act(() => root.unmount())
  root = createRoot(list)
  await draw(352)
  expect(folded()).toBe(true)
  expect(button()?.textContent).toBe('Show full message')
})

it('opens, letting go of the end of the chat, and closes', async () => {
  // The list looks at its height then, and has to see the open message.
  letGo.mockImplementation(() => expect(folded()).toBe(false))
  await draw(900)
  await act(() => button()?.click())
  expect(folded()).toBe(false)
  expect(button()?.textContent).toBe('Show less')
  expect(button()?.getAttribute('aria-expanded')).toBe('true')
  await act(() => button()?.click())
  expect(folded()).toBe(true)
  expect(letGo).toHaveBeenCalledOnce()
})

it('opens for the search of the browser, and the hit stays in view', async () => {
  await draw(900)
  const scrollBy = vi.fn()
  list.scrollBy = scrollBy
  fold().scrollTop = 420
  let at: number | undefined
  letGo.mockImplementation(() => {
    at = fold().scrollTop
  })
  await act(() => fold().dispatchEvent(new Event('scroll')))
  expect(folded()).toBe(false)
  // Back at its start already when it opens.
  expect(at).toBe(0)
  // Not before the list has seen the new height.
  expect(scrollBy).not.toHaveBeenCalled()
  await vi.waitFor(() => expect(scrollBy).toHaveBeenCalled())
  expect(scrollBy).toHaveBeenCalledWith(0, 420)
})

it('closes with its button where it was, not far down the chat', async () => {
  await draw(3000)
  await act(() => button()?.click())
  const scrollBy = vi.fn()
  list.scrollBy = scrollBy
  // What goes away was above the button.
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
    () => new DOMRect(0, folded() ? -2200 : 600, 100, 28),
  )
  await act(() => button()?.click())
  expect(folded()).toBe(true)
  expect(scrollBy).toHaveBeenCalledWith(0, -2800)
})

/** Not inside the test: the compiler takes a component for one of the module. */
function List({ measure }: { measure: () => void }) {
  useLayoutEffect(() => measure(), [measure])
  return <FoldedText>A long text</FoldedText>
}

it('is folded in the commit that draws it, before the list measures', async () => {
  const measure = vi.fn(folded)
  height = 900
  await act(() => root.render(<List measure={() => void measure()} />))
  expect(measure.mock.results[0]).toMatchObject({ value: true })
})

it('opens for a hit it hides, and not for one it shows', async () => {
  await draw(900)
  const text = document.createRange()
  text.selectNodeContents(fold().querySelector('div') as HTMLElement)
  const at = (bottom: number) => () => ({ bottom }) as DOMRect
  fold().getBoundingClientRect = at(176)
  text.getBoundingClientRect = at(100)
  await act(() => openFoldOver(text))
  expect(folded()).toBe(true)
  // In the part that fades out.
  text.getBoundingClientRect = at(160)
  await act(() => {
    openFoldOver(text)
    // Before the next draw: the list scrolls by it at once.
    expect(folded()).toBe(false)
  })
  expect(folded()).toBe(false)
  expect(button()?.textContent).toBe('Show less')
})
