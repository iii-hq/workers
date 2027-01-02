import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type KeptPlaces, keepPlace } from '../kept-place'

/** A pane that only scrolls as far as it has lines, as a browser's does. */
class Pane extends EventTarget {
  lines = 0
  #top = 0
  get scrollTop() {
    return this.#top
  }
  set scrollTop(to: number) {
    const top = Math.min(Math.max(to, 0), this.lines)
    if (top === this.#top) return
    this.#top = top
    this.dispatchEvent(new Event('scroll'))
  }
}

const open = (pane: Pane, places: KeptPlaces, id = 'a') => keepPlace(pane as unknown as HTMLElement, places, id)
const frames = (count: number) => vi.advanceTimersByTime(count * 16)

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('requestAnimationFrame', (run: () => void) => setTimeout(run, 16))
  vi.stubGlobal('cancelAnimationFrame', (id: number) => clearTimeout(id))
})
afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe('keepPlace', () => {
  it('goes back to where the tab was left, once its lines are drawn', () => {
    const places: KeptPlaces = new Map()
    const first = new Pane()
    first.lines = 5000
    const leave = open(first, places)
    first.scrollTop = 1234
    leave()
    first.scrollTop = 0
    expect(places.get('a')).toBe(1234)

    // The pane is new, and the diff in it takes some frames.
    const again = new Pane()
    open(again, places)
    frames(3)
    again.lines = 600
    frames(3)
    expect(places.get('a')).toBe(1234)
    again.lines = 5000
    frames(1)
    expect(again.scrollTop).toBe(1234)
    again.scrollTop = 40
    expect(places.get('a')).toBe(40)
  })

  it('leaves a pane alone that the person scrolls meanwhile', () => {
    const places: KeptPlaces = new Map([['a', 1234]])
    const pane = new Pane()
    pane.lines = 600
    open(pane, places)
    pane.dispatchEvent(new Event('wheel'))
    pane.scrollTop = 80
    pane.lines = 5000
    frames(5)
    expect(pane.scrollTop).toBe(80)
    expect(places.get('a')).toBe(80)
  })

  it('stops at the end of a diff that is shorter by now', () => {
    const places: KeptPlaces = new Map([['a', 1234]])
    const pane = new Pane()
    pane.lines = 100
    open(pane, places)
    frames(400)
    expect(pane.scrollTop).toBe(100)
    expect(vi.getTimerCount()).toBe(0)
  })

  it('starts another diff at its top', () => {
    const places: KeptPlaces = new Map([['a', 1234]])
    const pane = new Pane()
    pane.lines = 5000
    pane.scrollTop = 900
    open(pane, places, 'b')
    expect(pane.scrollTop).toBe(0)
  })
})
