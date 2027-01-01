import { describe, expect, it } from 'vitest'
import { type Mark, movedMark, newText } from './marks'
import { boxOf, keptText, lineWidth, MAX_TEXT, type Measure, settledText, textBlock, textSize } from './text'

const view = { width: 1000, height: 500 }
/** Every letter is half as wide as it is high. */
const measure: Measure = (text, size) => text.length * size * 0.5
const text = (words: string, x: number, y: number): Mark => ({
  id: 't',
  kind: 'text',
  note: '',
  text: words,
  size: 40,
  x,
  y,
})
const words = (mark: Mark) => textBlock(mark, view, measure).lines.map((line) => line.words)

describe('a text on the picture', () => {
  it('stands where it was put, in one line', () => {
    const block = textBlock(text('too dark', 0.2, 0.4), view, measure)
    expect(block).toMatchObject({ left: 200, top: 200, width: 160, height: 48 })
    expect(block.lines).toEqual([{ words: 'too dark', baseline: 238 }])
  })

  it('is whole at every edge: it moves in, and wraps at the picture’s width', () => {
    const corner = textBlock(text('too dark', 1, 1), view, measure)
    expect(corner.left + corner.width).toBeLessThanOrEqual(view.width)
    expect(corner.top + corner.height).toBeLessThanOrEqual(view.height)
    const long = Array.from({ length: 12 }, () => 'letters').join(' ')
    expect(words(text(long, 0.9, 0))).toHaveLength(2)
    expect(words(text(long, 0.9, 0)).join(' ')).toBe(long)
    expect(words(text('x'.repeat(60), 0, 0)).join('')).toBe('x'.repeat(60))
  })

  it('takes the pointer on all of its words', () => {
    const box = boxOf(text('too dark', 0.2, 0.4), view, measure)
    expect(box.left).toBeCloseTo(0.2)
    expect(box.right).toBeCloseTo(0.36)
    expect(box.bottom).toBeCloseTo(0.496)
  })

  it('is dragged from where it is seen, and stops with its last letter at the edge', () => {
    const settled = settledText(text('too dark', 1, 1), view, measure)
    expect(settled.x).toBeLessThan(0.84)
    const moved = movedMark(settled, 5, -5, boxOf(settled, view, measure))
    expect(moved.x).toBeCloseTo(0.84)
    expect(moved.y).toBeCloseTo(0)
  })

  it('has its first line at the pointer, in letters for the size of the picture', () => {
    const put = newText({ x: 0.5, y: 0.5 }, view, 40)
    expect(put.y * view.height).toBeCloseTo(226)
    expect(textSize({ width: 4000, height: 3000 })).toBe(167)
    expect(textSize({ width: 100, height: 80 })).toBe(12)
  })

  it('has letters and lines for the width of a long screenshot, not for its length', () => {
    const sizes = (width: number, height: number) => [textSize({ width, height }), lineWidth({ width, height })]
    expect(sizes(4000, 3000)).toEqual([167, 25])
    expect(sizes(1000, 2000)).toEqual([83, 13])
    expect(sizes(1200, 12_000)).toEqual([100, 15])
    expect(sizes(12_000, 1200)).toEqual([100, 15])
  })

  it('is never cut through a letter where it wraps', () => {
    const family = '👨‍👩‍👧‍👦'
    const accents = 'e\u0301'
    for (const letter of [family, accents, 'ที่']) {
      const lines = words(text(letter.repeat(40), 0, 0))
      expect(lines.length).toBeGreaterThan(1)
      for (const line of lines) expect(line.replaceAll(letter, '')).toBe('')
    }
  })
})

describe('a text that is kept', () => {
  it('is no longer than one may be, and ends with a whole letter', () => {
    expect(keptText(' too dark ')).toBe('too dark')
    expect(keptText('x'.repeat(203))).toBe('x'.repeat(MAX_TEXT))
    expect(keptText(`${'x'.repeat(199)}👨‍👩‍👧‍👦`)).toBe('x'.repeat(199))
    expect(keptText(`${' '.repeat(300)}x`)).toBe('x')
    expect(keptText(`${'x'.repeat(150)}${' '.repeat(100)}x`)).toBe('x'.repeat(150))
  })

  it('keeps something of a single letter that is longer', () => {
    const kept = keptText(`e${'\u0301'.repeat(300)}`)
    expect(kept).toHaveLength(MAX_TEXT)
    expect(keptText(`👩${'\u200d👩'.repeat(100)}`)).not.toMatch(/[\ud800-\udbff]$/)
  })
})
