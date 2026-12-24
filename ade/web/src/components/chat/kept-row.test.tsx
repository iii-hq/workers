import { describe, expect, it } from 'vitest'
import { knownEqual, later } from './kept-row'

const View = (_: { value: unknown }) => null

describe('knownEqual', () => {
  it.each([
    ['plain data', () => ({ a: [1, { b: null }], c: undefined })],
    ['maps and sets', () => new Map([['a', new Set([1, 2])]])],
    ['elements', () => <View key="k" value={{ a: 1 }} />],
    ['the same deferred call', () => later(Math.max, 1, 2)],
  ])('takes %s built twice for equal', (_, make) => {
    expect(knownEqual(make(), make())).toBe(true)
  })

  it.each([
    ['a changed value', { a: 1 }, { a: 2 }],
    ['one more key', { a: 1 }, { a: 1, b: undefined }],
    ['another key order', { a: 1, b: 2 }, { b: 2, a: 1 }],
    ['a longer list', [1], [1, 2]],
    ['a list and an object', [], {}],
    ['a map and a set', new Map(), new Set()],
    ['another map entry', new Map([['a', 1]]), new Map([['a', 2]])],
    ['another set member', new Set([1]), new Set([2])],
    ['two functions', () => 1, () => 1],
    ['a deferred call and a function', later(Math.max, 1), () => 1],
    ['a function and a deferred call', () => 1, later(Math.max, 1)],
    ['another argument', later(Math.max, 1), later(Math.max, 2)],
    ['another function called', later(Math.max, 1), later(Math.min, 1)],
    ['two dates', new Date(1), new Date(2)],
    ['two equal dates', new Date(1), new Date(1)],
    ['another element type', <View key="k" value={1} />, <p key="k">1</p>],
    ['another key', <View key="a" value={1} />, <View key="b" value={1} />],
    ['another prop', <View key="k" value={1} />, <View key="k" value={2} />],
  ])('does not take %s for equal', (_, a, b) => {
    expect(knownEqual(a, b)).toBe(false)
  })

  let reads = 0
  const message = () => ({
    output: {
      get rows() {
        reads++
        return 'a large output'
      },
    },
  })

  it('reads data once found equal only once', () => {
    const [drawn, copy] = [message(), message()]
    expect(knownEqual(drawn, copy)).toBe(true)
    reads = 0
    // As the next word does: a new row around the same two messages.
    expect(knownEqual([drawn], [copy])).toBe(true)
    expect(reads).toBe(0)
    expect(knownEqual({ output: { rows: 'changed' } }, copy)).toBe(false)
  })

  it('ties every copy to the first one, not to the one before', () => {
    // After each reconnect the row mounts again and draws the newest copy.
    const [first, second, third] = [message(), message(), message()]
    expect(knownEqual(first, second)).toBe(true)
    expect(knownEqual(second, third)).toBe(true)
    reads = 0
    expect(knownEqual(first, third)).toBe(true)
    expect(reads).toBe(0)
  })

  it('gives up on data that contains itself', () => {
    const loop = () => {
      const value: Record<string, unknown> = {}
      value.left = value
      value.right = value
      return value
    }
    expect(knownEqual(loop(), loop())).toBe(false)
  })
})
