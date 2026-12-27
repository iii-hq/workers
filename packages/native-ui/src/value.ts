/**
 * Reading and writing a place of a JSON value by its path (what ValueView's
 * `onEdit` gives, what Diff and ValueView hints take). Pure.
 */

import type { JsonValue, ValuePath } from './types'

const own = (value: object, key: string): boolean => Object.getOwnPropertyDescriptor(value, key) !== undefined

/** What `value` has at `path`; undefined when there is nothing there (null is a value). */
export function valueAt(value: JsonValue | undefined, path: ValuePath): JsonValue | undefined {
  let at: JsonValue | undefined = value
  for (const step of path) {
    if (typeof at !== 'object' || at === null) return undefined
    if (Array.isArray(at)) at = typeof step === 'number' ? at[step] : undefined
    else at = own(at, String(step)) ? at[String(step)] : undefined
  }
  return at
}

/**
 * A copy of `value` with `next` at `path`; only the objects and lists on the
 * way are new, and keys keep their order. A last step that is not there yet
 * adds the key, or the item right after a list's last. Any other path that
 * leads nowhere gives `value` back as it is.
 *
 *     <ValueView value={draft()} editable onEdit={(path, v) => setDraft((d) => withValueAt(d, path, v))} />
 */
export function withValueAt<T extends JsonValue>(value: T, path: ValuePath, next: JsonValue): T {
  return put(value, path, 0, next) as T
}

function put(value: JsonValue | undefined, path: ValuePath, i: number, next: JsonValue): JsonValue | undefined {
  if (i === path.length) return next
  if (typeof value !== 'object' || value === null) return value
  const step = path[i]
  const last = i === path.length - 1
  if (Array.isArray(value)) {
    if (typeof step !== 'number' || !Number.isInteger(step) || step < 0) return value
    if (step > value.length || (step === value.length && !last)) return value
    const item = put(value[step], path, i + 1, next)
    if (step < value.length && item === value[step]) return value
    const copy = value.slice()
    copy[step] = item as JsonValue
    return copy
  }
  const key = String(step)
  const had = own(value, key)
  if (!had && !last) return value
  const child = put(had ? value[key] : undefined, path, i + 1, next)
  if (had && child === value[key]) return value
  const copy: { [key: string]: JsonValue } = { ...value }
  // defineProperty: a key called __proto__ is data like any other.
  Object.defineProperty(copy, key, { value: child, enumerable: true, configurable: true, writable: true })
  return copy
}
