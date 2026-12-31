import { isValidElement, memo, type ReactNode, useState } from 'react'

/** Past this depth two values are not known to be equal. */
const MAX_DEPTH = 100

/**
 * Data once found equal, each copy to the first one. After a reconnect every
 * message is an equal copy, and a kept row would compare all its outputs again
 * on each word. Message data is replaced, never changed in place.
 */
const provenEqual = new WeakMap<object, object>()

/** Never the copy before: each would then keep the one before it in memory. */
const firstOf = (value: object) => provenEqual.get(value) ?? value

/** What made each `made` value, and from what. */
const parts = new WeakMap<object, readonly unknown[]>()

/**
 * `make(...args)` for handlers built on every draw: two of them are equal
 * when `make` and the arguments are. `make` may use nothing else that changes.
 */
export function made<Args extends unknown[], Value extends object>(
  make: (...args: Args) => Value,
  ...args: Args
): Value {
  const value = make(...args)
  parts.set(value, [make, ...args])
  return value
}

function bind<First, Rest extends unknown[], Result>(
  run: (first: First, ...rest: Rest) => Result,
  first: First,
) {
  return (...rest: Rest) => run(first, ...rest)
}

/** A `made` `(...rest) => run(first, ...rest)`. */
export function bound<First, Rest extends unknown[], Result>(
  run: (first: First, ...rest: Rest) => Result,
  first: First,
): (...rest: Rest) => Result {
  return made(bind<First, Rest, Result>, run, first)
}

function defer<Args extends unknown[], Result>(
  make: (...args: Args) => Result,
  ...args: Args
) {
  return () => make(...args)
}

/** A `made` `() => make(...args)`. */
export function later<Args extends unknown[], Result>(
  make: (...args: Args) => Result,
  ...args: Args
): () => Result {
  return made(defer<Args, Result>, make, ...args)
}

function isPlain(value: object): boolean {
  const proto = Object.getPrototypeOf(value)
  return proto === Object.prototype || proto === null
}

/**
 * Whether two values are known to be equal: the same one, or plain data and
 * elements with equal content. A function or a class instance never is unless
 * it is the same one or `made` of equal parts. Data means what JSON can hold,
 * plus Map and Set: symbol keys and hidden fields are not looked at.
 */
export function knownEqual(a: unknown, b: unknown, depth = 0): boolean {
  if (Object.is(a, b)) return true
  if (depth > MAX_DEPTH) return false
  const equal = (x: unknown, y: unknown) => knownEqual(x, y, depth + 1)
  if (!a || !b) return false
  const from = parts.get(a as object)
  if (from) return equal(from, parts.get(b as object))
  if (typeof a !== 'object' || typeof b !== 'object') return false
  if (isValidElement(a) || isValidElement(b)) {
    return (
      isValidElement(a) &&
      isValidElement(b) &&
      a.type === b.type &&
      a.key === b.key &&
      sameFields(a.props as object, b.props as object, equal)
    )
  }
  if (a instanceof Map && b instanceof Map) return equal([...a], [...b])
  if (a instanceof Set && b instanceof Set) return equal([...a], [...b])
  if (firstOf(a) === firstOf(b)) return true
  const same =
    Array.isArray(a) && Array.isArray(b)
      ? a.length === b.length && a.every((item, i) => equal(item, b[i]))
      : isPlain(a) && isPlain(b) && sameFields(a, b, equal)
  if (same) provenEqual.set(b, firstOf(a))
  return same
}

/** In order too: a call's arguments are shown in the order they came. */
function sameFields(
  a: object,
  b: object,
  equal: (x: unknown, y: unknown) => boolean,
): boolean {
  const keys = Object.keys(a)
  const others = Object.keys(b)
  return (
    keys.length === others.length &&
    keys.every(
      (key, i) =>
        key === others[i] &&
        equal(
          (a as Record<string, unknown>)[key],
          (b as Record<string, unknown>)[key],
        ),
    )
  )
}

function keeper<T>() {
  let kept: T | undefined
  return (value: T): T => {
    if (!knownEqual(kept, value)) kept = value
    return kept as T
  }
}

/** The value from before while the new one is equal: one check for every row. */
export function useKept<T>(value: T): T {
  const [keep] = useState(() => keeper<T>())
  return keep(value)
}

/**
 * A transcript row that draws again only when something in it changed. The
 * list builds every row anew on each streamed word; this compares the whole
 * new row with the drawn one, whatever props it has, so none can be missed.
 */
export const KeptRow = memo(function KeptRow({
  children,
}: {
  children: ReactNode
}) {
  return children
}, knownEqual)
