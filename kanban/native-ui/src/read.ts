/** Reading what a worker answered: a field of the wrong type takes its default, a bad entry is skipped. Pure: no `iii`. */

export type Raw = Record<string, unknown>

export const obj = (v: unknown): Raw | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Raw) : null)
export const str = (v: unknown, fallback = ''): string => (typeof v === 'string' ? v : fallback)
export const strOrNull = (v: unknown): string | null => (typeof v === 'string' && v ? v : null)
export const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : 0)
export const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
/** The objects of a list: whatever else is in it is skipped. */
export const objs = (v: unknown): Raw[] => arr(v).flatMap((x): Raw[] => (obj(x) ? [x as Raw] : []))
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

/** Whether two answers say the same. */
export function alike(a: unknown, b: unknown): boolean {
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return a === b
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i] && !alike(a[i], b[i])) return false
    return true
  }
  const [was, now] = [a as Raw, b as Raw]
  let more = 0
  for (const key in was) {
    if (was[key] !== now[key] && !alike(was[key], now[key])) return false
    more -= 1
  }
  for (const _ in now) more += 1
  return more === 0
}

/** What each thing was read from. */
const origin = new WeakMap<object, Raw>()

/**
 * What `read` makes of `raw`, or `before` itself while the worker says the same of it: a change of one ticket brings
 * the whole answer again, and reading all of it, then looking for what changed, takes longer than all the rest.
 */
export function again<T extends object>(raw: Raw, before: T | undefined, read: (raw: Raw) => T | null): T | null {
  if (before && alike(origin.get(before), raw)) return before
  const now = read(raw)
  if (now) origin.set(now, raw)
  return now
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
  const it = same ? was : all
  const from = origin.get(now)
  if (from) origin.set(it, from)
  return it as T
}
