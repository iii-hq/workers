/**
 * How much is drawn at once. One step of the script has a quarter of a second,
 * or the whole app ends, and GitHub has no such limit: a long talk, a long
 * text and a long patch come in parts, the next one when it is asked for.
 */

import type { Comment, Entry, Thread } from './api'

/** A comment longer than this shows how it begins. */
export const LONG = 4000
/** What one part weighs, in characters of Markdown. */
export const ROOM = 40_000
/** What a row costs beside its words, on the same scale. */
export const ROW = 400
/** A line of a patch. */
export const LINE = 25

type Speech = Pick<Comment, 'body'>
const speech = (c: Speech): number => ROW + Math.min(c.body.length, LONG)
export const threadWeight = (t: Pick<Thread, 'comments' | 'hunk'>): number =>
  t.comments.reduce((sum, c) => sum + speech(c), ROW + Math.min(t.hunk?.length ?? 0, ROW))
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

/** How a long text begins, up to the end of a paragraph; all of one that is not long. */
export function beginning(text: string, most = LONG): string {
  if (text.length <= most) return text
  const start = text.slice(0, most)
  const at = [start.lastIndexOf('\n\n'), start.lastIndexOf('\n'), start.lastIndexOf(' ')].find((i) => i > most / 2)
  return start.slice(0, at ?? most).trimEnd()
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
