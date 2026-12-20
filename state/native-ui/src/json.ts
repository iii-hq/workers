/** JSON values as the store holds them: telling them apart, comparing them, and walking them without trusting a key. */

import type { JsonObject, JsonValue, ValuePath } from '@iii-dev/native-ui'

export type Json = JsonValue
export type Path = ValuePath

export const isObject = (value: unknown): value is JsonObject =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const own = Object.prototype.hasOwnProperty
/** An own field only: a key called `constructor` is data like any other. */
export const has = (value: JsonObject, key: string): boolean => own.call(value, key)

/** Writes a field as data, also one called `__proto__`. */
export function put(target: JsonObject, key: string, value: Json): void {
  Object.defineProperty(target, key, { value, enumerable: true, configurable: true, writable: true })
}

/** Equal as JSON: the order of the keys does not count. `undefined` is "nothing there". */
export function same(a: Json | undefined, b: Json | undefined): boolean {
  if (a === b) return true
  if (Array.isArray(a)) {
    return Array.isArray(b) && a.length === b.length && a.every((item, i) => same(item, b[i]))
  }
  if (!isObject(a) || !isObject(b)) return false
  const keys = Object.keys(a)
  return keys.length === Object.keys(b).length && keys.every((key) => has(b, key) && same(a[key], b[key]))
}

/** A path as a person reads it: `customer.name`, `items[0].qty`. */
export function pathText(path: Path): string {
  return path.map((step, i) => (typeof step === 'number' ? `[${step}]` : i ? `.${step}` : step)).join('')
}

/**
 * Whether some number in it lost its value on the way here: JavaScript reads
 * an integer past 2^53 as its nearest double, and writing that back would
 * change data nobody touched.
 */
export function hasUnsafeNumber(value: Json | undefined): boolean {
  if (typeof value === 'number') return Number.isInteger(value) && !Number.isSafeInteger(value)
  if (Array.isArray(value)) return value.some(hasUnsafeNumber)
  return isObject(value) && Object.keys(value).some((key) => hasUnsafeNumber(value[key]))
}
