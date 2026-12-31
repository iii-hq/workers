/**
 * A save on an engine that doesn't compare with `expected`: what somebody
 * stored between the read and the write is replaced without a word. The
 * answer carries that value, so the operator is told. It isn't written back
 * for them: the value may also be a hand edit of the file that the engine
 * had refused.
 */

import { type Path, pathGet } from '../../lib/schema/path'
import { describeSetting } from '../../lib/schema/secret'
import type { JsonSchema, JsonValue, SetResponse } from './api'
import { jsonEqual } from './dirty'
import { mergeDraft } from './merge'
import type { SaveWarning } from './SaveBar'

const NAMED_AT_MOST = 3

/** The value a save replaced, when it isn't the one the save had read. */
export function replacedValue(
  response: SetResponse,
  read: JsonValue,
): JsonValue | undefined {
  const { old_value } = response
  if (old_value === null || old_value === undefined) return undefined
  return jsonEqual(old_value, read) ? undefined : old_value
}

/** The settings that differ, each as deep as both sides are objects. */
export function changedPaths(
  from: JsonValue | undefined,
  to: JsonValue | undefined,
  path: Path = [],
): Path[] {
  if (jsonEqual(from, to)) return []
  if (!isObject(from) || !isObject(to)) return [path]
  const keys = new Set([...Object.keys(from), ...Object.keys(to)])
  return [...keys].flatMap((key) =>
    changedPaths(from[key], to[key], [...path, key]),
  )
}

/**
 * The draft with the replaced changes in it. What was typed while the save
 * ran stays on top.
 */
export function takeInReplaced(
  read: JsonValue,
  written: JsonValue,
  replaced: JsonValue,
  draft: JsonValue,
): JsonValue {
  const both = mergeDraft(read, written, replaced).value
  return mergeDraft(written, draft, both).value
}

interface Replaced {
  /** What the save had read, wrote and replaced. */
  read: JsonValue
  written: JsonValue
  replaced: JsonValue
  /** The entry as another save of the form would write it. */
  form: JsonValue
  schema: JsonSchema | null
}

/**
 * What to tell the operator: what is back in the form, and by name and value
 * what is not. Nothing where both had stored the same.
 */
export function describeReplaced({
  read,
  written,
  replaced,
  form,
  schema,
}: Replaced): SaveWarning | undefined {
  const differs = (value: JsonValue, path: Path) =>
    !jsonEqual(pathGet(value, path), pathGet(replaced, path))
  const gone = changedPaths(read, replaced).filter((path) =>
    differs(written, path),
  )
  if (gone.length === 0) return undefined
  const lost = gone.filter((path) => differs(form, path))
  const parts = ['Saved, but over a change from somewhere else.']
  if (lost.length < gone.length) {
    const what = lost.length === 0 ? 'It' : 'Part of it'
    parts.push(`${what} is back in the form: save again to keep it.`)
  }
  if (lost.length > 0) {
    const named = lost.slice(0, NAMED_AT_MOST).map((path) => {
      const name = path.length === 0 ? 'All settings' : path.join('.')
      return `${name} (${describeSetting(pathGet(replaced, path), path, schema)})`
    })
    if (lost.length > named.length) {
      named.push(`${lost.length - named.length} more`)
    }
    parts.push(`Replaced: ${named.join(', ')}.`)
  }
  return {
    kind: 'warning',
    message: parts.join(' '),
    onlyWhileDirty: lost.length === 0,
  }
}

function isObject(
  value: JsonValue | undefined,
): value is { [key: string]: JsonValue } {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}
