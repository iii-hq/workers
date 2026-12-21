/** JSON values as the store holds them: telling them apart, comparing them, and walking them without trusting a key. */

import type { JsonObject, JsonValue, ValuePath } from '@iii-dev/native-ui'
import type { Size } from './format'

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

/** What is at a path; undefined: nothing. */
export const at = (value: Json | undefined, path: Path): Json | undefined => path.reduce<Json | undefined>(step, value)

export function step(from: Json | undefined, name: string | number): Json | undefined {
  if (Array.isArray(from)) return typeof name === 'number' ? from[name] : undefined
  return isObject(from) && has(from, String(name)) ? from[String(name)] : undefined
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

/** Whether some number in it is past what a double holds: a text of digits can say it, JSON cannot. */
export function hasInfinity(value: Json): boolean {
  if (typeof value === 'number') return !Number.isFinite(value)
  if (Array.isArray(value)) return value.some(hasInfinity)
  return isObject(value) && Object.keys(value).some((key) => hasInfinity(value[key]))
}

/** The worker's order of keys: by their UTF-8 bytes, which is by code point. */
export function byteOrder(a: string, b: string): number {
  let i = 0
  while (i < a.length && i < b.length && a[i] === b[i]) i++
  if (i === a.length || i === b.length) return a.length - b.length
  // Inside a pair: compare from its first half.
  const low = (text: string) => (text.charCodeAt(i) & 0xfc00) === 0xdc00
  if (i > 0 && low(a) && low(b)) i--
  return (a.codePointAt(i) ?? 0) - (b.codePointAt(i) ?? 0)
}

/** Whether it has more text than `chars`, or more fields and items than `fields`; stops counting there. */
export function isOver(value: Json, chars: number, fields: number): boolean {
  let [text, places] = [0, 0]
  const walk = (at: Json): boolean => {
    if (++places > fields) return true
    if (typeof at === 'string') text += at.length
    else if (Array.isArray(at)) return at.some(walk)
    else if (isObject(at)) {
      return Object.keys(at).some((key) => {
        text += key.length
        return text > chars || walk(at[key])
      })
    }
    return text > chars
  }
  return walk(value)
}

/** What makes a value larger than `chars` of text or `fields`; null when it is not. */
export function sizeOver(value: Json, chars: number, fields: number): Size | null {
  if (!isOver(value, chars, fields)) return null
  return isOver(value, chars, Number.POSITIVE_INFINITY)
    ? { bytes: JSON.stringify(value).length, floor: true }
    : { fields }
}
