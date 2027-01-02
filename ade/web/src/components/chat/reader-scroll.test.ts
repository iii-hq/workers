// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  actsInField,
  isReturning,
  onReaderScroll,
  scrollsList,
} from './reader-scroll'

let list: HTMLElement
let stop: () => void
const scrolled = vi.fn()

beforeEach(() => {
  scrolled.mockClear()
  list = document.body.appendChild(document.createElement('section'))
  list.innerHTML = '<p>text</p><textarea></textarea>'
  stop = onReaderScroll(list, scrolled)
})
afterEach(() => {
  stop()
  list.remove()
})

const wheel = (init: WheelEventInit) =>
  list.dispatchEvent(new WheelEvent('wheel', init))
const touch = (type: string, x: number, y: number) =>
  list.dispatchEvent(
    Object.assign(new Event(type), { touches: [{ clientX: x, clientY: y }] }),
  )
const key = (target: Element | null, name: string) =>
  target?.dispatchEvent(
    new KeyboardEvent('keydown', { key: name, bubbles: true }),
  )

describe('a person scrolls the list', () => {
  it('by the wheel, but not sideways over a table', () => {
    wheel({ deltaX: -60, deltaY: -4 })
    wheel({ deltaY: -30, shiftKey: true })
    expect(scrolled).not.toHaveBeenCalled()
    wheel({ deltaX: 2, deltaY: -30 })
    expect(scrolled).toHaveBeenCalledOnce()
  })

  it('by a finger, but not sideways', () => {
    touch('touchstart', 100, 100)
    touch('touchmove', 40, 96)
    expect(scrolled).not.toHaveBeenCalled()
    touch('touchstart', 100, 100)
    touch('touchmove', 98, 60)
    expect(scrolled).toHaveBeenCalledOnce()
  })

  it('by the keys that scroll, but not while typing in it', () => {
    key(list.querySelector('textarea'), 'ArrowUp')
    key(list.querySelector('p'), 'a')
    expect(scrolled).not.toHaveBeenCalled()
    key(list.querySelector('p'), 'PageUp')
    expect(scrolled).toHaveBeenCalledOnce()
  })

  it('by the scroll bar: a scroll while the mouse is held', () => {
    list.dispatchEvent(new Event('scroll'))
    expect(scrolled).not.toHaveBeenCalled()
    list.dispatchEvent(new MouseEvent('mousedown'))
    list.dispatchEvent(new Event('scroll'))
    window.dispatchEvent(new MouseEvent('mouseup'))
    list.dispatchEvent(new Event('scroll'))
    expect(scrolled).toHaveBeenCalledOnce()
  })
})

describe('coming back to the end', () => {
  const at = (scrollTop: number) =>
    ({ scrollTop, scrollHeight: 1000, clientHeight: 100 }) as HTMLElement

  it('takes a person, and having left the end', () => {
    const state = { person: true, left: false }
    // The first pixels up: the end is still near.
    expect(isReturning(state, at(890))).toBe(false)
    expect(isReturning(state, at(500))).toBe(true)
    expect(isReturning(state, at(870))).toBe(true)
    expect(isReturning({ person: false, left: true }, at(870))).toBe(false)
  })
})

describe('a key or a wheel is meant for the list', () => {
  it('also over a box: the wheel and the finger scroll the list there', () => {
    const box = list.querySelector('textarea') as Element
    for (const target of [list, list.querySelector('p') as Element, box]) {
      expect(scrollsList(list, target, 'up')).toBe(true)
      expect(scrollsList(list, target, 'down')).toBe(true)
    }
  })

  it('but not a key that acts in the box it is typed in', () => {
    const box = list.querySelector('textarea')
    expect(actsInField(box, 'ArrowUp')).toBe(true)
    expect(actsInField(box, 'Home')).toBe(true)
    expect(actsInField(box, 'PageUp')).toBe(false)
    expect(actsInField(list, 'ArrowUp')).toBe(false)
  })

  it('but not in output that can still scroll that way itself', () => {
    list.innerHTML = '<pre style="overflow-y: auto"><code>out</code></pre>'
    const output = list.querySelector('pre') as HTMLElement
    const line = output.querySelector('code') as HTMLElement
    const ways = () => [
      scrollsList(list, line, 'up'),
      scrollsList(list, line, 'down'),
    ]
    expect(ways()).toEqual([true, true])
    Object.defineProperty(output, 'scrollHeight', { value: 500 })
    expect(ways()).toEqual([true, false])
    output.scrollTop = 200
    expect(ways()).toEqual([false, false])
    output.scrollTop = 499.4
    expect(ways()).toEqual([false, true])
  })
})
