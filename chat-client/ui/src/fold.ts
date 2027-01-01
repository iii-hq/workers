/** Text that would fill the screen folds as code does. */

import { closeOf, FENCE } from './parse'

/** More lines than this fold, to so many. */
const LONG = 60
const FOLDED = 40
/** About as many letters stand in a line. */
const WIDE = 90
/** A block of code folds by itself: it is never higher. */
const CODE = 17

/** The beginning of a long text, or null when it is not too long. Nothing is cut within a block of code. */
export function beginningOf(text: string): string | null {
  const lines = text.split('\n')
  let high = 0
  let begins: string | null = null
  for (let i = 0; i < lines.length && (high <= LONG || begins === null); i++) {
    const line = lines[i]
    const fence = FENCE.exec(line)
    if (fence) {
      const from = i
      i = closeOf(lines, i, fence[1])
      high += Math.min(i - from, CODE)
    } else {
      const room = (FOLDED - high) * WIDE
      high += Math.max(1, Math.ceil(line.length / WIDE))
      // One line alone can be as long as all of it.
      if (begins === null && line.length > room + WIDE * (LONG - FOLDED)) {
        const short = line.slice(0, room).replace(/\s+\S*$/, '')
        begins = [...lines.slice(0, i), `${short}…`].join('\n')
      }
    }
    if (high >= FOLDED) begins ??= lines.slice(0, i + 1).join('\n')
  }
  return high > LONG ? begins : null
}
