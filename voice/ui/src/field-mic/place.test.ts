import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MIC_SIZE, placeIn, proseField } from './place'

const box = (height: number, width = 400) => ({ left: 100, right: 100 + width, top: 50, bottom: 50 + height, width, height })
const free = () => true

describe('where the mic stands in a box', () => {
  it('takes the lower corner, beside the scroll bar', () => {
    expect(placeIn(box(100), 0, free)).toEqual({ left: 500 - 4 - MIC_SIZE, top: 150 - 4 - MIC_SIZE })
    expect(placeIn(box(100), 15, free)?.left).toBe(500 - 15 - 4 - MIC_SIZE)
  })
  it('goes to the upper corner when something stands in the lower one', () => {
    expect(placeIn(box(100), 0, (_x, y) => y < 100)).toEqual({ left: 500 - 4 - MIC_SIZE, top: 54 })
  })
  it('stays away from a box that is covered, scrolled away or too small', () => {
    expect(placeIn(box(100), 0, () => false)).toBeNull()
    expect(placeIn(box(32), 0, free)).toBeNull()
    expect(placeIn(box(100, 90), 0, free)).toBeNull()
  })
})

describe('which boxes get a mic', () => {
  /** Just enough of a text box to ask it. */
  class Box {
    disabled = false
    readOnly = false
    constructor(private readonly attributes: Record<string, string> = {}, private readonly inside: string[] = [], private readonly dialog: object | null = null) {}
    getAttribute(name: string) { return this.attributes[name] ?? null }
    closest(selector: string) {
      if (selector.includes('dialog')) return this.dialog
      return this.inside.some((one) => selector.includes(one)) ? {} : null
    }
  }
  const gets = (box: object) => proseField(box as unknown as Element) === box
  beforeEach(() => { vi.stubGlobal('HTMLTextAreaElement', Box) })
  afterEach(() => vi.unstubAllGlobals())

  it('is one for sentences', () => {
    expect(gets(new Box())).toBe(true)
    expect(gets(new Box({ spellcheck: 'true' }))).toBe(true)
    expect(gets({})).toBe(false)
  })
  it('is none for code and keys, one that takes no text, or one that says no', () => {
    expect(gets(new Box({ spellcheck: 'false' }))).toBe(false)
    expect(gets(Object.assign(new Box(), { readOnly: true }))).toBe(false)
    expect(gets(Object.assign(new Box(), { disabled: true }))).toBe(false)
    for (const inside of ['.monaco-editor', '.xterm', '[data-dictation="off"]']) expect(gets(new Box({}, [inside]))).toBe(false)
  })
  it('is none where the composer\'s own mic stands already', () => {
    expect(gets(new Box({}, [], { querySelector: () => ({}) }))).toBe(false)
    expect(gets(new Box({}, [], { querySelector: () => null }))).toBe(true)
  })
})
