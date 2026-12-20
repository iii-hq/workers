/**
 * Saving an edited value: only what the person changed, as `state::update`
 * ops, over what the key holds now. A field someone else changed meanwhile
 * stops the save and shows both values; a change elsewhere in the value is
 * kept, and said.
 */

import type { JsonObject } from '@iii-dev/native-ui'
import { changedPaths } from './feed'
import { listed } from './format'
import { has, hasUnsafeNumber, isObject, type Json, type Path, pathText, put, same } from './json'

/** The ops of `state::update` this app sends. A string `path` is one literal first-level key; a list, literal segments. */
export type Op =
  | { type: 'set'; path: string; value: Json }
  | { type: 'remove'; path: string }
  | { type: 'merge'; path: string[]; value: JsonObject }

export interface Conflict {
  path: Path
  /** What it was when the person began, what they made it, and what it is now. undefined: not there. */
  base: Json | undefined
  mine: Json | undefined
  theirs: Json | undefined
}

export type Plan =
  /** Already what the person wants. */
  | { kind: 'nothing' }
  /** The key is no longer there. */
  | { kind: 'gone' }
  | { kind: 'conflict'; conflicts: Conflict[] }
  /** It cannot be written without changing something else; `why` says what, in words. */
  | { kind: 'refused'; why: string }
  /** `current` is the value the ops were worked out on, `expected` what it should become. */
  | { kind: 'write'; ops: Op[]; current: Json; expected: Json; kept: Path[] }

/** A path the worker refuses or reads otherwise: names it guards, the empty one, too long or too deep (state/README.md). */
const GUARDED = new Set(['__proto__', 'constructor', 'prototype', ''])
const MAX_SEGMENT_BYTES = 256
const MAX_PATH = 32
const MAX_MERGE_DEPTH = 16
const MAX_MERGE_KEYS = 1024

const step = (at: Json | undefined, key: string | number): Json | undefined =>
  Array.isArray(at)
    ? typeof key === 'number'
      ? at[key]
      : undefined
    : isObject(at) && has(at, String(key))
      ? at[String(key)]
      : undefined
export const at = (value: Json | undefined, path: Path): Json | undefined => path.reduce<Json | undefined>(step, value)

/**
 * What the person changed: the deepest object fields that differ. A list is
 * one value, since no op reaches inside one.
 */
export function editsOf(base: Json | undefined, mine: Json | undefined): string[][] {
  const found: string[][] = []
  const walk = (a: Json | undefined, b: Json | undefined, path: string[]) => {
    if (isObject(a) && isObject(b)) {
      for (const key of Object.keys(a)) walk(a[key], has(b, key) ? b[key] : undefined, [...path, key])
      for (const key of Object.keys(b)) if (!has(a, key)) walk(undefined, b[key], [...path, key])
    } else if (!same(a, b)) found.push(path)
  }
  walk(base, mine, [])
  return found
}

/**
 * A copy of `value` with what `next` says at each path, or without what is
 * there when that is undefined. Each object on the way is copied once: one
 * copy for every field of a wide value would not fit a step.
 */
export function withEach(
  value: Json | undefined,
  paths: readonly Path[],
  next: (path: Path, i: number) => Json | undefined,
): Json | undefined {
  const copied = new Set<Json>()
  const own = (at: Json | undefined): JsonObject => {
    if (isObject(at) && copied.has(at)) return at
    const copy: JsonObject = {}
    if (isObject(at)) for (const key of Object.keys(at)) put(copy, key, at[key])
    copied.add(copy)
    return copy
  }
  let root = value
  paths.forEach((path, i) => {
    const to = next(path, i)
    if (!path.length) {
      root = to
      return
    }
    let at = own(root)
    root = at
    for (const name of path.slice(0, -1)) {
      const child = own(step(at, name))
      put(at, String(name), child)
      at = child
    }
    const last = String(path[path.length - 1])
    if (to === undefined) delete at[last]
    else put(at, last, to)
  })
  return root
}

function utf8Bytes(text: string): number {
  let bytes = 0
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4
  }
  return bytes
}
const plain = (key: string) => !GUARDED.has(key) && utf8Bytes(key) <= MAX_SEGMENT_BYTES

/** Whether `merge` takes it as it is: nothing guarded among its keys, and not too deep or wide. */
function mergeable(value: Json, depth = 1): boolean {
  if (Array.isArray(value)) return depth <= MAX_MERGE_DEPTH && value.every((item) => mergeable(item, depth + 1))
  if (!isObject(value)) return true
  const keys = Object.keys(value)
  return (
    depth <= MAX_MERGE_DEPTH &&
    keys.length <= MAX_MERGE_KEYS &&
    keys.every((key) => plain(key) && mergeable(value[key], depth + 1))
  )
}

/** `merge`s of the edited fields of one first-level field, or null when one of them has no op of its own. */
function mergesFor(edits: readonly string[][], expected: Json, current: Json): Op[] | null {
  const merges = new Map<string, { path: string[]; value: JsonObject }>()
  for (const path of edits) {
    const value = at(expected, path)
    // No op removes a nested key, and `merge` replaces a parent that is not an object.
    if (path.length < 2 || path.length > MAX_PATH || value === undefined || !path.every(plain)) return null
    const parent = path.slice(0, -1)
    if (!parent.every((_, i) => isObject(at(current, parent.slice(0, i + 1))))) return null
    const id = JSON.stringify(parent)
    const merge = merges.get(id) ?? { path: parent, value: {} }
    put(merge.value, path[path.length - 1], value)
    merges.set(id, merge)
  }
  const ops = [...merges.values()]
  return ops.every((op) => mergeable(op.value)) ? ops.map((op) => ({ type: 'merge', ...op })) : null
}

/**
 * The fewest writes that turn `current` into `expected`: a `merge` for nested
 * fields, the first-level field whole where no op reaches further, and the
 * value itself where not even that has one.
 */
function opsFor(edits: readonly string[][], expected: Json, current: Json): Op[] {
  const whole: Op[] = [{ type: 'set', path: '', value: expected }]
  if (!isObject(current) || !isObject(expected)) return whole
  const byField = new Map<string, string[][]>()
  for (const path of edits) {
    if (!path.length || !plain(path[0])) return whole
    const paths = byField.get(path[0])
    if (paths) paths.push(path)
    else byField.set(path[0], [path])
  }
  return [...byField].flatMap(([field, paths]): Op[] => {
    const merges = mergesFor(paths, expected, current)
    if (merges) return merges
    return [
      has(expected, field) ? { type: 'set', path: field, value: expected[field] } : { type: 'remove', path: field },
    ]
  })
}

/**
 * How to save `mine`, edited from `base`, over `current`: what the key holds
 * now (undefined: it is gone).
 */
export function planSave(base: Json, mine: Json, current: Json | undefined): Plan {
  const edits = editsOf(base, mine)
  if (!edits.length) return { kind: 'nothing' }
  if (current === undefined) return { kind: 'gone' }

  const conflicts = new Map<string, Conflict>()
  const left: string[][] = []
  for (const edit of edits) {
    let path = edit
    if (same(at(mine, edit), at(current, edit))) continue // They made the same change.
    // Its object may be gone, or something else now: then that is what conflicts.
    while (path.length && !isObject(at(current, path.slice(0, -1)))) path = path.slice(0, -1)
    if (path.length === edit.length && same(at(base, edit), at(current, edit))) left.push(edit)
    else {
      conflicts.set(JSON.stringify(path), {
        path,
        base: at(base, path),
        mine: at(mine, path),
        theirs: at(current, path),
      })
    }
  }
  if (conflicts.size) return { kind: 'conflict', conflicts: [...conflicts.values()] }
  if (!left.length) return { kind: 'nothing' }

  const expected = withEach(current, left, (path) => at(mine, path)) as Json
  // What changed since the person began, and they did not touch.
  const touched = new Set(edits.map((edit) => JSON.stringify(edit)))
  const kept = editsOf(base, current).filter((path) => !touched.has(JSON.stringify(path)))

  const ops = opsFor(left, expected, current)
  // JavaScript could not hold the number: writing it back would change it.
  if (ops.some((op) => 'value' in op && hasUnsafeNumber(op.value))) {
    return {
      kind: 'refused',
      why: 'Saving this would also write back a number too large for this app to hold exactly.',
    }
  }
  return { kind: 'write', ops, current, expected, kept }
}

/** What `state::update` answered. */
export interface Written {
  before: Json | undefined
  after: Json | undefined
  errors: string[]
}

/** One place of a value, as it was and as it is. */
export interface Changed {
  path: Path
  before: Json | undefined
  after: Json | undefined
}

export type Outcome =
  /** `also`: what the store changed on its own while it wrote. */
  | { kind: 'saved'; value: Json; line: string; also: Changed[] }
  /** Saved, over a change that landed between the check and the write. */
  | { kind: 'overwrote'; value: Json; over: Changed[] }
  /** The worker applied some ops and refused others. */
  | { kind: 'partly'; value: Json; line: string }
  /**
   * It was deleted between the check and the write, which made it again: with
   * only the fields written, unless `expected` is what it holds.
   */
  | { kind: 'revived'; value: Json; expected: Json }
  /** Deleted, and nothing was written. */
  | { kind: 'gone' }

/** One of them is, or is inside, the other. */
export const meets = (a: Path, b: Path): boolean => a.every((name, i) => i >= b.length || b[i] === name)

/** Where an op writes. */
function regions(op: Op): string[][] {
  if (op.type === 'merge') return Object.keys(op.value).map((key) => [...op.path, key])
  return [op.path === '' ? [] : [op.path]]
}

/**
 * Reads the answer against the plan. `state::update` has no condition, so what
 * landed between the check and the write is found afterwards, in the value it
 * says it wrote over.
 */
export function readSave(plan: Extract<Plan, { kind: 'write' }>, written: Written): Outcome {
  const { current, expected } = plan
  const value = written.after ?? null
  // The worker answers null for a key that was not there.
  if ((written.before ?? null) === null && current !== null) {
    return value === null ? { kind: 'gone' } : { kind: 'revived', value, expected }
  }
  if (written.errors.length)
    return { kind: 'partly', value, line: `Not all of it was saved: ${listed(written.errors)}` }
  const places = plan.ops.flatMap(regions)
  const lost = places.flatMap((place) =>
    editsOf(at(current, place), at(written.before, place)).map((rest): Conflict => {
      const path = [...place, ...rest]
      return { path, base: at(current, path), mine: at(expected, path), theirs: at(written.before, path) }
    }),
  )
  const over = lost
    .filter((c) => !same(c.mine, c.theirs))
    .map((c) => ({ path: c.path, before: c.theirs, after: c.mine }))
  if (over.length) return { kind: 'overwrote', value, over }
  if (!places.every((place) => same(at(value, place), at(expected, place)))) {
    return { kind: 'partly', value, line: 'The store kept something else than what was sent. Check the value.' }
  }
  // A store that rewrites the whole value may not give back what it read: on
  // Redis an empty list becomes an object, and a long number loses its last digits.
  const asked = withEach(written.before, places, (place) => at(value, place))
  const also = editsOf(asked, value).map((path) => ({ path, before: at(asked, path), after: at(value, path) }))
  const kept = plan.kept.length ? `, and kept the new ${listed(plan.kept.map(pathText))}` : ''
  return { kind: 'saved', value, line: `Saved${kept}`, also }
}

/** `items and cents`: places in words. */
export const namesOf = (places: readonly { path: Path }[]): string =>
  listed(places.map(({ path }) => pathText(path) || 'the value'))

/** `2 changes` as the save bar counts them: the fields that differ, a list item by item. */
export const changeCount = (base: Json, mine: Json): number => changedPaths(base, mine).total
