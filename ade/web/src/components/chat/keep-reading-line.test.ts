// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { keepReadingLine, type ReadingLineKeeper } from './keep-reading-line'

/** jsdom lays nothing out: one line of text, and where it stands. */
let lineAt = 100
let resized = () => {}
let scroller: HTMLElement
let keeper: ReadingLineKeeper
const move = vi.fn((delta: number) => {
  lineAt -= delta
})

beforeEach(() => {
  vi.useFakeTimers()
  move.mockClear()
  lineAt = 100
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: () => void) {
        resized = callback
      }
      observe() {}
      disconnect() {}
    },
  )
  scroller = document.body.appendChild(document.createElement('section'))
  scroller.innerHTML = '<div><p>The line</p></div>'
  scroller.getBoundingClientRect = () => new DOMRect(0, 0, 800, 600)
  const text = scroller.querySelector('p')?.firstChild
  Object.assign(document, {
    caretPositionFromPoint: () => ({ offsetNode: text, offset: 0 }),
  })
  Range.prototype.getBoundingClientRect = () => new DOMRect(0, lineAt, 0, 20)
  keeper = keepReadingLine({
    scroller,
    content: scroller.firstElementChild as HTMLElement,
    enabled: () => true,
    move,
  })
  // Still for long enough: the line is held from here.
  resized()
  vi.runAllTimers()
})
afterEach(() => {
  keeper.stop()
  scroller.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('puts the line back when something above it grows', () => {
  lineAt += 40
  resized()
  expect(move.mock.calls).toEqual([[40]])
})

it('makes a correction it took over only once', () => {
  lineAt += 40
  expect(keeper.takes(40)).toBe(true)
  resized()
  scroller.dispatchEvent(new WheelEvent('wheel', { deltaY: 40 }))
  expect(move.mock.calls).toEqual([[40]])
})

it('still makes it when the line goes before that', () => {
  lineAt += 40
  expect(keeper.takes(40)).toBe(true)
  scroller.dispatchEvent(new WheelEvent('wheel', { deltaY: 40 }))
  expect(move.mock.calls).toEqual([[40]])
  // From here on the list corrects by itself again.
  expect(keeper.takes(10)).toBe(false)
})

it('leaves a jump where it landed', () => {
  keeper.letGo()
  // The rows around it are drawn, and the list corrects for them by itself.
  lineAt -= 500
  expect(keeper.takes(-12)).toBe(false)
  scroller.dispatchEvent(new Event('scroll'))
  resized()
  expect(move).not.toHaveBeenCalled()
})

it('holds what was opened, and not the line that it pushes away', () => {
  const head = document.createElement('button')
  head.setAttribute('aria-expanded', 'false')
  let headAt = 20
  head.getBoundingClientRect = () => new DOMRect(0, headAt, 200, 28)
  scroller.firstElementChild?.prepend(head)
  head.click()
  // The batch opens below its header.
  lineAt += 56
  resized()
  expect(move).not.toHaveBeenCalled()
  headAt += 30
  resized()
  expect(move.mock.calls).toEqual([[30]])
})
