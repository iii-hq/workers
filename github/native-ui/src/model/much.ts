/**
 * How much is drawn at once. One step of the script has a quarter of a second,
 * or the whole app ends, and GitHub has no such limit: a long talk, a long
 * text and a long patch come in parts, the next one when it is asked for.
 */

import type { Comment, Entry, Thread } from './api'

/** A comment longer than this shows how it begins; what a page is about has twice that. */
export const LONG = 4000
/** What a picture, a recording or a fold costs, in characters: a text shows one for each this many. */
const MARK = 400
/** The most of one text that is ever drawn here. The rest is on GitHub. */
export const WHOLE = 20_000
/** What one part weighs, in characters of Markdown. */
export const ROOM = 24_000
/** What a row costs beside its words, on the same scale. */
export const ROW = 400
/** A line of a patch. */
export const LINE = 25

const MARKS = /!\[|<(?:img|video|details)\b|^[ \t]{0,9}https:\/\/github\.com\//gim
/** Where each of the first `most` pictures, recordings and folds of a text begins. */
function marks(text: string, most: number): number[] {
  const out: number[] = []
  MARKS.lastIndex = 0
  while (out.length < most) {
    const m = MARKS.exec(text)
    if (!m) break
    out.push(m.index)
  }
  return out
}

type Speech = Pick<Comment, 'body'>
export const speech = (c: Speech): number => {
  const start = c.body.slice(0, LONG)
  return ROW + start.length + MARK * marks(start, LONG / MARK).length
}
/** Of a thread this long, how it began and where it is; what lies between comes when asked for. */
const [MANY, ENDS] = [8, 4]
/** Its first, the ones between, and its last. */
export function threadParts<T>(all: readonly T[]): [first: T[], between: T[], last: T[]] {
  const at = all.length < MANY ? 1 : all.length - ENDS
  return [all.slice(0, 1), all.slice(1, at), all.slice(at)]
}
export const threadWeight = (t: Pick<Thread, 'comments' | 'hunk'>): number => {
  const [first, , last] = threadParts(t.comments)
  return [...first, ...last].reduce((sum, c) => sum + speech(c), 2 * ROW + Math.min(t.hunk?.length ?? 0, ROW))
}
export const entryWeight = (e: Pick<Entry, 'body' | 'threads'>): number =>
  e.threads.reduce((sum, t) => sum + threadWeight(t), speech(e))

/** How many of them, from the first, fit in the room; one at least. */
export function fitting<T>(all: readonly T[], weigh: (one: T) => number, room = ROOM): number {
  let [n, left] = [0, room]
  while (n < all.length) {
    left -= weigh(all[n])
    if (left < 0 && n > 0) break
    n++
  }
  return n
}

/**
 * How a text begins that is long, or full of pictures: up to the end of a
 * paragraph. All of one that is neither.
 */
export function beginning(text: string, most = LONG): string {
  const start = text.slice(0, most)
  const end = marks(start, Math.floor(most / MARK) + 1)[Math.floor(most / MARK)] ?? start.length
  if (end === text.length) return text
  const cut = start.slice(0, end)
  const at = [cut.lastIndexOf('\n\n'), cut.lastIndexOf('\n'), cut.lastIndexOf(' ')].find((i) => i > end / 2)
  return cut.slice(0, at ?? end).trimEnd()
}

/** What tells one thing of a list from the others. */
const nameOf = (v: object): string => {
  const o = v as Record<string, unknown>
  return [o.kind, o.repo, o.number, o.path, o.comment, o.id, o.login, o.name].join(' ')
}

/**
 * `now`, with every part of `was` that says the same: what is on screen stays
 * as it is after another reading, with what the person is writing in it.
 */
export function reuse<T>(was: T, now: T): T {
  if (was === now || !was || !now || typeof was !== 'object' || typeof now !== 'object') return now
  if (Array.isArray(now)) {
    if (!Array.isArray(was)) return now
    const known = new Map<string, unknown>()
    for (const one of was) if (one && typeof one === 'object') known.set(nameOf(one), one)
    const out = now.map((one) => (one && typeof one === 'object' ? reuse(known.get(nameOf(one)), one) : one))
    return (out.length === was.length && out.every((one, i) => one === was[i]) ? was : out) as T
  }
  if (Array.isArray(was)) return now
  const [a, b] = [was as Record<string, unknown>, now as Record<string, unknown>]
  const out: Record<string, unknown> = {}
  const keys = Object.keys(b)
  let equal = keys.length === Object.keys(a).length
  for (const key of keys) {
    out[key] = reuse(a[key], b[key])
    equal = equal && out[key] === a[key]
  }
  return (equal ? was : out) as T
}
