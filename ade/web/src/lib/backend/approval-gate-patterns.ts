/**
 * The approval gate's rule grammar, as far as the console has to read it
 * (`approval-gate/src/permissions`): `*` globs, a `<namespace>/` in front, and
 * which stored `rules` the gate takes as a list.
 */

import { splitNamespace } from '@/lib/backend/approval-gate-lists'
import type { JsonValue } from '@/pages/Configuration/tabs/WorkersTab/api'

/** Ids from before machines were namespaces; the gate refuses a rule on one. */
const OLD_MESH_PREFIX = /^(hub|peer)::/

/** Whether `*` globs in `pattern` cover the whole of `id`. */
export function globCovers(pattern: string, id: string): boolean {
  const source = pattern
    .split('*')
    .map((part) => part.replace(/[.^$|?+()[\]{}\\]/g, '\\$&'))
    .join('.*')
  return new RegExp(`^${source}$`).test(id)
}

/**
 * Whether an entry of `always_ask` or `never` stops this call. In doubt it
 * does: a call that names no namespace may be in the entry's, and what an
 * environment variable stands for isn't known here.
 */
export function stops(
  pattern: string,
  call: { functionId: string; namespace?: string },
): boolean {
  if (pattern.includes('${')) return true
  const [namespace, id] = splitNamespace(pattern)
  if (namespace !== null) {
    return (
      (!call.namespace || call.namespace === namespace) &&
      globCovers(id, call.functionId)
    )
  }
  return (
    globCovers(id, call.functionId) ||
    // The gate still reads a bare pattern as `<namespace>::<id>` too.
    (!!call.namespace &&
      globCovers(id, `${call.namespace}::${call.functionId}`))
  )
}

/**
 * The entry that names exactly this function, or null when the gate would
 * read it as something else: a pattern, a namespace, an old mesh id.
 */
export function exactEntry(
  functionId: string,
  namespace?: string,
): string | null {
  if (!functionId || /[\s\uFEFF!*?[{]/.test(functionId)) return null
  if (OLD_MESH_PREFIX.test(functionId) || functionId.startsWith('/'))
    return null
  if (namespace) {
    return /[\s\uFEFF!*?[{:/]/.test(namespace)
      ? null
      : `${namespace}/${functionId}`
  }
  return splitNamespace(functionId)[0] === null ? functionId : null
}

function isObject(value: JsonValue): value is Record<string, JsonValue> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function readablePattern(pattern: string): boolean {
  const [namespace, id] = splitNamespace(pattern)
  if (pattern.startsWith('/') || OLD_MESH_PREFIX.test(id)) return false
  return namespace === null || !(/[*?[{]/.test(namespace) || /^(\/|$)/.test(id))
}

const RULE_KEYS = new Set(['function', 'action', 'rule_id', 'modes', 'args'])
const MODES: readonly JsonValue[] = ['manual', 'auto', 'full']

function readableConstraint(value: JsonValue): boolean {
  if (!isObject(value) || Object.keys(value).length !== 1) return false
  return 'equals' in value || typeof value.matches === 'string'
}

function readableRule(rule: JsonValue): boolean {
  if (typeof rule === 'string') {
    const deny = rule.startsWith('!')
    const pattern = deny ? rule.slice(1) : rule
    return readablePattern(pattern) && !(deny && pattern === '')
  }
  if (!isObject(rule)) return false
  const { function: pattern, action, rule_id, modes, args } = rule
  return (
    Object.keys(rule).every((key) => RULE_KEYS.has(key)) &&
    typeof pattern === 'string' &&
    pattern !== '' &&
    readablePattern(pattern) &&
    (action === 'allow' || action === 'deny') &&
    (rule_id == null || typeof rule_id === 'string') &&
    (modes == null ||
      (Array.isArray(modes) && modes.every((mode) => MODES.includes(mode)))) &&
    (args == null ||
      (isObject(args) && Object.values(args).every(readableConstraint)))
  )
}

/**
 * The stored `rules` if the gate reads them as a whole, else null. With one
 * line it can't read, it allows nothing from the list. Missing rules are the
 * gate's built-in ones, which a list written here would replace. Whether a
 * `matches` expression compiles, only the gate knows.
 */
export function readableRules(value: JsonValue | undefined) {
  return Array.isArray(value) && value.every(readableRule) ? value : null
}
