/** Reading what a worker answered: a field of the wrong type takes its default, a bad entry is skipped. Pure: no `iii`. */

export type Raw = Record<string, unknown>

export const obj = (v: unknown): Raw | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Raw) : null)
export const str = (v: unknown, fallback = ''): string => (typeof v === 'string' ? v : fallback)
export const strOrNull = (v: unknown): string | null => (typeof v === 'string' && v ? v : null)
export const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0)
export const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
export const strings = (v: unknown): string[] => arr(v).filter((s): s is string => typeof s === 'string')

/** Entries of `v` read by `read`, the bad ones skipped; a repeated id keeps its last entry, where it last is. */
export function each<T extends { id: string }>(v: unknown, read: (raw: Raw) => T | null): T[] {
  const byId = new Map<string, T>()
  for (const entry of arr(v)) {
    const raw = obj(entry)
    const item = raw && read(raw)
    if (!item) continue
    byId.delete(item.id)
    byId.set(item.id, item)
  }
  return [...byId.values()]
}

/** A number, or null for anything else. */
export const numOrNull = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
/** A count: a whole number, 0 or more. */
export const countOf = (v: unknown): number => Math.max(0, Math.round(num(v)))

/**
 * `next`, with every part of it that says the same as in `before` being the
 * very one of `before`: what is on screen from it is then left alone.
 */
export function shared<T>(before: unknown, next: T): T {
  if (Object.is(before, next)) return next
  if (Array.isArray(next)) {
    if (!Array.isArray(before)) return next
    const all = next.map((v, i) => shared(before[i], v))
    return (all.length === before.length && all.every((v, i) => v === before[i]) ? before : all) as T
  }
  const [was, now] = [obj(before), obj(next)]
  if (!was || !now) return next
  const all: Raw = {}
  let same = Object.keys(was).length === Object.keys(now).length
  for (const key of Object.keys(now)) {
    all[key] = shared(was[key], now[key])
    same &&= all[key] === was[key] && key in was
  }
  return (same ? was : all) as T
}
