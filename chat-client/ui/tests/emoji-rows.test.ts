import { expect, it } from 'vitest'
import { FEW, type Known } from '../src/emoji'
import { groupAt, heightOf, inRows, near, step, TITLE } from '../src/emoji-rows'

const group = (name: string, count: number): Known['groups'][number] => ({
  name,
  emoji: Array.from({ length: count }, (_, i) => ({ ...FEW.all[0], emoji: `${name}${i}` })),
})
const rows = inRows([group('One', 10), group('Two', 3)], 8, 36)

it('puts each group under its name', () => {
  expect(rows.map((row) => [row.title ?? row.emoji.length, row.top])).toEqual([
    ['One', 0],
    [8, TITLE],
    [2, TITLE + 36],
    ['Two', TITLE + 72],
    [3, 2 * TITLE + 72],
  ])
  expect(heightOf(rows)).toBe(2 * TITLE + 108)
  expect(heightOf([])).toBe(0)
})

it('knows which group is seen', () => {
  const at = (top: number) => groupAt(rows, top)?.title
  expect([at(0), at(TITLE + 70), at(TITLE + 72), at(900)]).toEqual(['One', 'One', 'Two', 'Two'])
  expect(groupAt(inRows([group('', 3)], 8, 36), 0)).toBeUndefined()
})

it('draws only what is near, and the one with the focus', () => {
  const many = inRows([group('Many', 1870)], 8, 36)
  const drawn = near(many, 4000, 232, 36, 0)
  expect(drawn.length).toBeLessThan(16)
  expect(drawn.some((row) => row.top <= 4000 && row.top + row.height > 4000)).toBe(true)
  // Tab still finds its button when it is scrolled away.
  expect(drawn[0].first).toBe(0)
})

it('goes with the arrows, over the line between two groups', () => {
  expect(step(rows, 1, 'ArrowDown')).toBe(9)
  expect(step(rows, 7, 'ArrowDown')).toBe(9)
  expect(step(rows, 9, 'ArrowDown')).toBe(11)
  expect(step(rows, 11, 'ArrowUp')).toBe(9)
  expect(step(rows, 12, 'ArrowRight')).toBe(12)
  expect(step(rows, 10, 'ArrowLeft')).toBe(9)
  expect(step(rows, 10, 'End')).toBe(12)
  // Up from the first row leads out, down from the last nowhere.
  expect(step(rows, 3, 'ArrowUp')).toBeNull()
  expect(step(rows, 11, 'ArrowDown')).toBeNull()
  expect(step(rows, 3, 'a')).toBeNull()
})
