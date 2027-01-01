import { expect, it } from 'vitest'
import { beginningOf } from '../src/fold'

const lines = (count: number) => Array.from({ length: count }, (_, i) => `line ${i + 1}`)

it('folds text of more than 60 lines to 40', () => {
  expect(beginningOf(lines(60).join('\n'))).toBeNull()
  expect(beginningOf(lines(61).join('\n'))).toBe(lines(40).join('\n'))
})

it('counts long lines as they break', () => {
  const long = Array.from({ length: 25 }, () => 'word '.repeat(50)).join('\n')
  expect(beginningOf(long)?.split('\n')).toHaveLength(14)
  const one = beginningOf('word '.repeat(1500))
  expect(one).toMatch(/word…$/)
  expect(one?.length).toBeLessThan(40 * 90 + 2)
})

it('leaves a block of code whole: it folds by itself', () => {
  const code = ['```rust', ...lines(200), '```']
  expect(beginningOf(['See:', ...code, 'Good?'].join('\n'))).toBeNull()
  // Its end is beyond the fortieth line, and what comes after it folds.
  const text = [...lines(35), ...code, ...lines(20)]
  expect(beginningOf(text.join('\n'))).toBe([...lines(35), ...code].join('\n'))
})
