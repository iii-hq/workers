/** The tries of a message that gave up, as a row of steps, and a value's changes. */

import type { JsonValue, StepItem } from '@iii-dev/native-ui'
import type { Letter } from './api'
import { MINUTE, SECOND, spanText } from './time'

/** `+80 s`: seconds up to two minutes, so that a doubling reads as one. */
const gap = (ms: number): string =>
  `+${ms >= SECOND && ms <= 2 * MINUTE ? `${Math.round(ms / SECOND)} s` : spanText(ms)}`

/** The tries of a message, the first at the start. Null when nothing is known of when they were made. */
export function stepsOf(letter: Letter): StepItem[] | null {
  if (letter.tries.length) {
    // The worker keeps the last ones: with fewer than were made, the first here is not the first.
    const all = letter.tries.length >= letter.attempts
    return letter.tries.map((t, i) => {
      const before = letter.tries[i - 1]
      const title = before ? gap(Math.max(0, t.at - before.at)) : all ? 'first' : 'before'
      return { title, state: 'failed' }
    })
  }
  if (letter.waitMs === null || letter.attempts < 1 || letter.attempts > 16) return null
  return Array.from({ length: letter.attempts }, (_, i) => ({
    title: i ? gap((letter.waitMs as number) * 2 ** (i - 1)) : 'first',
    state: 'failed',
  }))
}

/** How many different errors the tries ended with. */
export const errorsOf = (letter: Letter): number => new Set(letter.tries.map((t) => t.error)).size

/** How many places of a value differ from what it was. */
export function changesIn(before: JsonValue, after: JsonValue): number {
  if (before === after) return 0
  const both = (v: JsonValue) => v !== null && typeof v === 'object'
  if (!both(before) || !both(after) || Array.isArray(before) !== Array.isArray(after)) return 1
  const [a, b] = [before as Record<string, JsonValue>, after as Record<string, JsonValue>]
  let n = 0
  for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
    n += key in a && key in b ? changesIn(a[key], b[key]) : 1
  }
  return n
}
