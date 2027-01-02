/**
 * A new reading that says the same is the same object: what is drawn from it
 * isn't drawn again. Thirty projects are read twice a minute, and most of the
 * time nothing changed.
 */

type Obj = Record<string, unknown>
const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v)
const idOf = (v: unknown): unknown => (isObj(v) ? v.id : undefined)

/** `next`, with each part that says what the old one said being the old one. A list's rows are found by their `id`. */
export function reuse<T>(old: unknown, next: T): T {
  if (Object.is(old, next)) return next
  if (Array.isArray(next)) {
    if (!Array.isArray(old)) return next
    const byId = next.length && idOf(next[0]) !== undefined ? new Map(old.map((v) => [idOf(v), v])) : null
    const out = next.map((v, i) => reuse(byId ? byId.get(idOf(v)) : old[i], v))
    return (sameList(old, out) ? old : out) as T
  }
  if (!isObj(next) || !isObj(old)) return next
  const keys = Object.keys(next)
  let same = keys.length === Object.keys(old).length
  const out: Obj = {}
  for (const k of keys) {
    out[k] = reuse(old[k], (next as Obj)[k])
    if (!(k in old) || !Object.is(out[k], old[k])) same = false
  }
  return (same ? old : out) as T
}

/** `had` on its way to be `next`: so many of what is new or changed is taken over, and what is gone goes. */
export function towards<T extends { id: string }>(had: readonly T[], next: readonly T[], most: number): readonly T[] {
  const old = new Map(had.map((x) => [x.id, x]))
  let left = most
  const out = next.flatMap((x) => {
    const was = old.get(x.id)
    if (was === x || left-- > 0) return [x]
    return was ?? []
  })
  return left < 0 ? out : next
}

/** The same things in the same order. */
export const sameList = (a: readonly unknown[], b: readonly unknown[]): boolean =>
  a === b || (a.length === b.length && a.every((v, i) => Object.is(v, b[i])))
export const sameMap = <K, V>(a: ReadonlyMap<K, V>, b: ReadonlyMap<K, V>): boolean =>
  a === b || (a.size === b.size && [...a].every(([k, v]) => b.has(k) && Object.is(b.get(k), v)))

/**
 * What is about to be sent, as text to tell it from another: a thing by its
 * id, for what is told of it may move while a finger stays, and everything
 * else by all it says.
 */
export const markOf = (what: unknown): string =>
  JSON.stringify(what, (at, v) => (at && isObj(v) ? (v.id ?? v.handoff ?? v) : v))
