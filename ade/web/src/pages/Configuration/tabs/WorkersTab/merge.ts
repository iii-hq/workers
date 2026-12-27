/**
 * Three-way merge of a configuration entry: what the open form started
 * from, the draft in it, and what is stored now.
 *
 * `configuration::set` replaces the whole entry, so a draft written as it is
 * would put back every value an agent, a second device or a terminal changed
 * while the form was open. Only what the form changed goes on top of the
 * stored value. A setting changed on both sides, to different values, is
 * reported and keeps the draft's value until the operator chooses.
 *
 * Objects merge key by key. A list counts as one setting: which of its
 * items correspond is not known.
 */

import { type Path, pathGet, pathSet, pathUnset } from '../../lib/schema/path'
import type { JsonValue } from './api'
import { jsonEqual } from './dirty'

type JsonObject = { [key: string]: JsonValue }

export interface MergeResult {
  value: JsonValue
  /** Settings changed on both sides, to different values. */
  conflicts: Path[]
}

function isObject(value: JsonValue | undefined): value is JsonObject {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function own(value: JsonObject, key: string): JsonValue | undefined {
  return Object.hasOwn(value, key) ? value[key] : undefined
}

export function mergeDraft(
  base: JsonValue,
  draft: JsonValue,
  stored: JsonValue,
): MergeResult {
  const conflicts: Path[] = []
  const value = merge(base, draft, stored, [], conflicts)
  return { value: value ?? null, conflicts }
}

function merge(
  base: JsonValue | undefined,
  draft: JsonValue | undefined,
  stored: JsonValue | undefined,
  path: Path,
  conflicts: Path[],
): JsonValue | undefined {
  if (jsonEqual(draft, base)) return stored
  if (jsonEqual(stored, base) || jsonEqual(draft, stored)) return draft
  if (isObject(base) && isObject(draft) && isObject(stored)) {
    const entries: [string, JsonValue][] = []
    // The stored order first, so a save does not shuffle the entry.
    const keys = new Set([...Object.keys(stored), ...Object.keys(draft)])
    for (const key of keys) {
      const merged = merge(
        own(base, key),
        own(draft, key),
        own(stored, key),
        [...path, key],
        conflicts,
      )
      if (merged !== undefined) entries.push([key, merged])
    }
    return Object.fromEntries(entries)
  }
  conflicts.push(path)
  return draft
}

function startsWith(path: Path, prefix: Path): boolean {
  return prefix.every((token, index) => path[index] === token)
}

/**
 * The open conflicts after another merge: the new ones, and the earlier ones
 * they do not cover, as long as the draft still differs from what is stored.
 */
export function openConflicts(
  earlier: readonly Path[],
  found: readonly Path[],
  draft: JsonValue,
  stored: JsonValue,
): Path[] {
  const kept = earlier.filter(
    (path) =>
      !found.some((next) => startsWith(path, next) || startsWith(next, path)),
  )
  return [...kept, ...found].filter(
    (path) => !jsonEqual(pathGet(draft, path), pathGet(stored, path)),
  )
}

/** The draft with the stored value at `path`, removed where it is not set. */
export function takeStored(
  draft: JsonValue,
  stored: JsonValue,
  path: Path,
): JsonValue {
  const value = pathGet(stored, path)
  return value === undefined
    ? (pathUnset(draft, path) ?? null)
    : pathSet(draft, path, value)
}
