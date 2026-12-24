import { expect, it } from 'vitest'
import { fitLabels } from './RulerLabels'

it('keeps 12-hour labels clear of their neighbors and the now-edge at 240px', () => {
  const ticks = [4, 64, 124, 184]
  expect(
    fitLabels(
      ticks.map((left) => ({ left, width: 76 })),
      240,
    ),
  ).toEqual([true, false, true, false])
  expect(
    fitLabels(
      ticks.map((left) => ({ left, width: 56 })),
      240,
    ),
  ).toEqual([true, true, true, true])
})
