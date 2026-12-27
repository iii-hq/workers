import { describe, expect, it } from 'vitest'
import { groundFor } from './picture-ground'

const CLEAR = [0, 0, 0, 0]
const BLACK = [10, 10, 10, 255]
const WHITE = [250, 250, 250, 255]
const RED = [220, 40, 40, 255]

/** `[colour, how many]`, one after the other. */
const pixels = (...parts: [number[], number][]) =>
  parts
    .flatMap(([color, count]) => Array.from({ length: count }, () => color))
    .flat()

describe('the ground a picture needs', () => {
  it.each([
    ['a black logo on nothing', pixels([CLEAR, 60], [BLACK, 40]), 'light'],
    ['a white logo on nothing', pixels([CLEAR, 60], [WHITE, 40]), 'dark'],
    [
      'one with a spot of colour',
      pixels([CLEAR, 60], [BLACK, 39], [RED, 1]),
      'light',
    ],
    ['a coloured logo', pixels([CLEAR, 60], [RED, 40]), null],
    ['black and white', pixels([CLEAR, 60], [BLACK, 20], [WHITE, 20]), null],
    ['one with its own ground', pixels([CLEAR, 5], [BLACK, 95]), null],
    ['an empty one', pixels([CLEAR, 100]), null],
    ['nothing at all', [], null],
  ])('%s', (_, picture, ground) => {
    expect(groundFor(picture)).toBe(ground)
  })
})
