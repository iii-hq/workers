/** The rules of a MessageField (field.mjs), held against each other over many texts: vectors/field.json has the cases that are written by hand. */
import { describe, expect, it } from 'vitest'
import { changeOf, Field, moved, placeIn, type Run, runsIn } from '../src/field.mjs'

/** The same numbers each time. */
function dice(seed: number) {
  let state = seed
  return (n: number) => {
    state = (state * 1_103_515_245 + 12_345) % 2_147_483_648
    return Math.floor((state / 2_147_483_648) * n)
  }
}
const LETTERS = ['a', 'a', 'b', ' ', '\n', '😀', '😁', '*', '日']
const text = (roll: (n: number) => number, most: number) =>
  Array.from({ length: roll(most) }, () => LETTERS[roll(LETTERS.length)]).join('')
const halves = (s: string) => /(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]|[\uD800-\uDBFF](?![\uDC00-\uDFFF])/.test(s)

describe('a change', () => {
  it('makes the new text of the old one, and never cuts a pair', () => {
    const roll = dice(1)
    for (let i = 0; i < 3000; i++) {
      const [before, after] = [text(roll, 9), text(roll, 9)]
      const change = changeOf(before, after)
      if (!change) {
        expect(before).toBe(after)
        continue
      }
      const { at, gone, come } = change
      expect(before.slice(0, at) + come + before.slice(at + gone), JSON.stringify([before, after])).toBe(after)
      const parts = [before.slice(0, at), before.slice(at, at + gone), before.slice(at + gone), come]
      expect(parts.some(halves), JSON.stringify([before, after])).toBe(false)
    }
  })
})

describe('the runs a host moves', () => {
  it('stay inside the text, whole and in their order, whatever is typed', () => {
    const roll = dice(2)
    for (let i = 0; i < 400; i++) {
      const field = new Field()
      field.type(text(roll, 12))
      const runs = Array.from({ length: 4 }, () => [roll(14), roll(14), roll(8)] as Run)
      field.look([runs, field.count])
      for (let step = 0; step < 8; step++) {
        const from = roll(field.text.length + 1)
        field.select(from, from + roll(4))
        field.type(text(roll, 4))
        // What is drawn is what a look of the same runs would draw: nothing is left to hold to the text.
        expect(runsIn(field.text, field.runs), field.text).toEqual(field.runs)
        for (const at of field.caret) expect(placeIn(field.text, at)).toBe(at)
      }
    }
  })

  it('say the same letters after a change somewhere else', () => {
    const roll = dice(3)
    const marked = 'XYZ'
    for (let i = 0; i < 500; i++) {
      const [before, after, came] = [text(roll, 6), text(roll, 6), text(roll, 6)]
      const old = before + marked + after
      const run: Run = [before.length, before.length + marked.length, 1]
      for (const next of [before + came + marked + after, `${before + marked} ${after}`.replace(marked, marked)]) {
        const [[from, to]] = moved([run], changeOf(old, next))
        expect(next.slice(from, to).startsWith(marked) || next.slice(from, to).endsWith(marked)).toBe(true)
      }
    }
  })
})
