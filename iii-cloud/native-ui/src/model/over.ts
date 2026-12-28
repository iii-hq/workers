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

/** The parts of a row: what is before a stretch, the stretch, and what is after it. `wide` 0: it is as wide as what is in it. */
export interface Stretched {
  before: number
  wide: number
  after: number
}
/**
 * Where the middle of something `wide` dp wide is to be, `at` 0 to 1. At the
 * very ends there is no room for half of it: it stays inside, whole, and at
 * the end itself where it is known how wide the `chart` is. A line (0) has no
 * middle to speak of.
 */
export function stretchAt(at: number, wide: number, chart?: number): Stretched {
  const half = Math.min(at, 1 - at)
  if (wide && half * (chart ?? NARROW) >= wide / 2) return { before: at - half, wide: 2 * half, after: 1 - at - half }
  const before = wide && chart ? Math.round(at) : at
  return { before, wide: 0, after: 1 - before }
}

/** One letter of a number over a chart. */
const LETTER = 7
/** The least between two of them. */
export const APART = 5
/** How much a finger has at each side of one, where nothing else is. */
const FINGER = 12

export interface Label<T> {
  /** Which ones it is for, the oldest first. */
  of: T[]
  /** What is empty in front of it, in dp. */
  before: number
  /** What is pressed with it at its left and at its right. */
  left: number
  right: number
}
export interface Labels<T> {
  labels: Label<T>[]
  /** What is empty after the last one. */
  after: number
}

export const numberText = (n: number): string => `#${n}`
/** `#56 to #58`, and one by its number. */
export const rangeText = (numbers: readonly number[]): string =>
  [...new Set([Math.min(...numbers), Math.max(...numbers)])].map(numberText).join(' to ')
/** Two that share a place are both said; more than two by the first and the last. */
export const wideOf = (numbers: readonly number[]): number =>
  numbers.length === 2 ? wideOf([numbers[0]]) + APART + wideOf([numbers[1]]) : rangeText(numbers).length * LETTER

/**
 * The line of numbers over a chart `width` dp wide: each in the middle over
 * its own, and those that would touch as one label, in the middle over all of
 * its own. `marks`: the oldest first, `at` 0 to 1. The line is one row, so
 * that in larger text a number pushes the next one and never lies on it.
 */
export function numbersOver<T extends { number: number; at: number }>(marks: readonly T[], width: number): Labels<T> {
  const put = (of: T[]) => {
    const wide = wideOf(of.map((m) => m.number))
    const middle = ((of[0].at + of[of.length - 1].at) / 2) * width
    const from = Math.max(0, Math.min(width - wide, middle - wide / 2))
    return { of, from, to: from + wide }
  }
  const all = marks.map((m) => put([m]))
  for (let i = 0; i + 1 < all.length; ) {
    if (all[i].to + APART <= all[i + 1].from) i++
    else {
      all.splice(i, 2, put([...all[i].of, ...all[i + 1].of]))
      // It is wider now, and may touch the one before it.
      i = Math.max(0, i - 1)
    }
  }
  const gap = (i: number): number => Math.max(0, (all[i]?.from ?? width) - (all[i - 1]?.to ?? 0))
  // Between two of them each has a half at most.
  const side = (i: number): number => Math.min(FINGER, all[i] && i ? gap(i) / 2 : gap(i))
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

/** Some bars of a log, in a part of the chart (0 to 1) as wide as their time. */
export interface Bars {
  wide: number
  warn: readonly number[]
  error: readonly number[]
}
/**
 * The bars of a log at their own time. iii cloud begins them at its own whole
 * steps, up to one after the span begins, and the last one may end after it:
 * drawn from edge to edge each would stand up to a step off. The last one is a
 * part of its own then, as wide as what the span has of it. Every part is one
 * of the span, and not its time: no app takes a share over a million.
 */
export function barsOver(
  t: { from: number; every: number; warn: readonly number[]; error: readonly number[] } | null,
  span: { from: number; to: number },
): { before: number; parts: Bars[]; after: number } {
  const n = t ? Math.min(t.warn.length, Math.ceil((span.to - t.from) / t.every)) : 0
  if (!t || n < 1) return { before: 0, parts: [], after: 0 }
  const over = t.from + n * t.every - span.to
  const long = span.to - span.from
  const cut = (from: number, to: number, wide: number): Bars => ({
    wide: wide / long,
    warn: t.warn.slice(from, to),
    error: t.error.slice(from, to),
  })
  return {
    before: Math.max(0, t.from - span.from) / long,
    parts:
      over > 0
        ? [cut(0, n - 1, (n - 1) * t.every), cut(n - 1, n, t.every - over)].filter((x) => x.warn.length)
        : [cut(0, n, n * t.every)],
    after: Math.max(0, -over) / long,
  }
}
