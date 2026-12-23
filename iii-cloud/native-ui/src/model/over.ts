/**
 * What stands over a chart, each thing at its own time. A box as wide as what
 * is in it can't be put there by the share of the row before it: that share is
 * of what the box leaves, so it stands off its time by up to half of itself,
 * to the left in the later half of a chart. A version drawn twenty minutes
 * before it was there points at the wrong cause. So the thing stands in the
 * middle of a stretch that has its time in the middle (`stretchAt`), and what
 * is said of it, which is wider, has a line of its own (`numbersOver`).
 */

/** The narrowest chart there is, in dp, but for the small ones of a list. */
const NARROW = 280

/** The parts of a row: what is before a stretch, the stretch, and what is after it. `own`: it is as wide as what is in it. */
export interface Stretched {
  before: number
  own: boolean
  wide: number
  after: number
}
/**
 * Where the middle of something `wide` dp wide is to be, `at` 0 to 1. At the
 * very ends there is no room for half of it: it stays inside, whole, and at
 * the end itself where it is known how wide the `chart` is.
 */
export function stretchAt(at: number, wide: number, chart?: number): Stretched {
  const half = Math.min(at, 1 - at)
  // A line has no middle to speak of.
  if (!wide) return { before: at, own: true, wide: 0, after: 1 - at }
  if (half * (chart ?? NARROW) < wide / 2) {
    const before = chart === undefined ? at : Math.round(at)
    return { before, own: true, wide: 0, after: 1 - before }
  }
  return { before: at - half, own: false, wide: 2 * half, after: 1 - at - half }
}

/** One letter of a number over a chart. */
const LETTER = 7
/** The least between two of them. */
export const APART = 5
/** How much a finger has at each side of one, where nothing else is. */
const FINGER = 12

export interface Label {
  /** Which ones it is for, by their place in the list, the oldest first. */
  of: number[]
  /** What is empty in front of it, in dp. */
  before: number
  /** What is pressed with it at its left and at its right. */
  left: number
  right: number
}
export interface Labels {
  labels: Label[]
  /** What is empty after the last one. */
  after: number
}

export const numberText = (n: number): string => `#${n}`
export const rangeText = (numbers: readonly number[]): string =>
  `${numberText(Math.min(...numbers))} to ${numberText(Math.max(...numbers))}`
const long = (text: string): number => text.length * LETTER
/** Two that share a place are both said; more than two by the first and the last. */
export const wideOf = (numbers: readonly number[]): number =>
  numbers.length > 2
    ? long(rangeText(numbers))
    : numbers.reduce((a, n) => a + long(numberText(n)), 0) + APART * (numbers.length - 1)

/**
 * The line of numbers over a chart `width` dp wide: each in the middle over
 * its own, and those that would touch as one label, in the middle over all of
 * its own. `marks`: the oldest first, `at` 0 to 1. The line is one row, so
 * that in larger text a number pushes the next one and never lies on it.
 */
export function numbersOver(marks: readonly { number: number; at: number }[], width: number, pressed = false): Labels {
  const room = Math.max(1, width)
  const put = (of: number[]) => {
    const wide = wideOf(of.map((i) => marks[i].number))
    const middle = ((marks[of[0]].at + marks[of[of.length - 1]].at) / 2) * room
    return { of, wide, from: Math.max(0, Math.min(room - wide, middle - wide / 2)) }
  }
  const all = marks.map((_, i) => put([i]))
  for (let i = 0; i + 1 < all.length; ) {
    if (all[i].from + all[i].wide + APART <= all[i + 1].from) {
      i++
      continue
    }
    all.splice(i, 2, put([...all[i].of, ...all[i + 1].of]))
    // It is wider now, and may touch the one before it.
    i = Math.max(0, i - 1)
  }
  const gap = (i: number): number => Math.max(0, (all[i]?.from ?? room) - (i ? all[i - 1].from + all[i - 1].wide : 0))
  // Between two of them each has a half at most.
  const side = (i: number): number =>
    pressed ? Math.min(FINGER, i === 0 || i === all.length ? gap(i) : gap(i) / 2) : 0
  return {
    labels: all.map(({ of }, i) => ({
      of,
      before: gap(i) - side(i) * (i ? 2 : 1),
      left: side(i),
      right: side(i + 1),
    })),
    after: gap(all.length) - side(all.length),
  }
}

/** Some bars of a log, in a part of the chart as wide as their time. */
export interface Bars {
  wide: number
  warn: readonly number[]
  error: readonly number[]
}
/**
 * The bars of a log at their own time. iii cloud begins them at its own whole
 * steps, up to one after the span begins, and the last one may end after it:
 * drawn from edge to edge each would stand up to a step off. The last one is a
 * part of its own then, as wide as what the span has of it.
 */
export function barsOver(
  t: { from: number; every: number; warn: readonly number[]; error: readonly number[] } | null,
  span: { from: number; to: number },
): { before: number; parts: Bars[]; after: number } {
  const n = t ? Math.min(t.warn.length, Math.ceil((span.to - t.from) / t.every)) : 0
  if (!t || n < 1) return { before: 0, parts: [], after: 0 }
  const over = t.from + n * t.every - span.to
  const cut = (from: number, to: number, wide: number): Bars => ({
    wide,
    warn: t.warn.slice(from, to),
    error: t.error.slice(from, to),
  })
  return {
    before: Math.max(0, t.from - span.from),
    parts:
      over > 0
        ? [cut(0, n - 1, (n - 1) * t.every), cut(n - 1, n, t.every - over)].filter((x) => x.warn.length)
        : [cut(0, n, n * t.every)],
    after: Math.max(0, -over),
  }
}
