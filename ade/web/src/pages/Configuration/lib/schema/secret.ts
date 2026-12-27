/**
 * A setting's value as text for a surface other than the worker's own form,
 * without the secrets in it. Hides when in doubt: a hidden harmless value
 * costs less than a shown key.
 */

import type { JsonSchema, JsonValue } from '../../tabs/WorkersTab/api'
import type { Path } from './path'
import { resolveSchema } from './ref-resolver'

export const HIDDEN = 'Hidden'

/** Words that name a secret, as a whole word of the setting's name. */
const SECRET_WORD =
  /(^|_)(api_?keys?|keys?|token|secrets?|pass|passwd|pwd|passwords?|passphrase|credentials?|auth|authorization|bearer|cookies?|pem|dsn|connection_string)(_|$)/i
/** `max_tokens` is a number; a list of tokens is not. */
const TOKENS = /(^|_)(access|refresh|api|auth|bearer)_tokens$|^tokens$/i
/** `scheme://user:password@host`, `password=…`, a PEM block. */
const SECRET_TEXT =
  /:\/\/[^/\s]*@|\b(password|passwd|pwd|secret|token|(api|access)?_?key|sig|signature)=|-----BEGIN/i

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** `apiKey`, `APIKey` and `api-key` name the same thing. */
function isSecretName(name: string): boolean {
  const words = name
    .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
    .replace(/([A-Z])([A-Z][a-z])/g, '$1_$2')
    .replace(/[^A-Za-z0-9]+/g, '_')
  return SECRET_WORD.test(words) || TOKENS.test(words)
}

/** The schema and every branch it may take, however deep, refs resolved. */
function branches(
  schema: JsonSchema,
  root: JsonSchema,
  seen = new Set<unknown>(),
): JsonSchema[] {
  const resolved = resolveSchema(schema, { root })
  // `$ref` alone answers the same object each time; a wrapper does not.
  if (seen.has(schema) || seen.has(resolved)) return []
  seen.add(schema).add(resolved)
  const nested = [resolved.oneOf, resolved.anyOf, resolved.allOf]
    .filter(Array.isArray)
    .flat()
    .filter(isObject)
  return [resolved, ...nested.flatMap((node) => branches(node, root, seen))]
}

function isSecretSchema(nodes: readonly JsonSchema[]): boolean {
  return nodes.some(
    (node) => node.writeOnly === true || node.format === 'password',
  )
}

function childSchemas(
  nodes: readonly JsonSchema[],
  token: string | number,
  root: JsonSchema,
): JsonSchema[] {
  return nodes.flatMap((node) => {
    const named = isObject(node.properties) ? node.properties[token] : undefined
    const children =
      typeof token === 'number'
        ? [node.items].flat()
        : [named ?? node.additionalProperties]
    return children.filter(isObject).flatMap((child) => branches(child, root))
  })
}

/** `value` with every secret in it replaced. */
function withoutSecrets(
  value: JsonValue,
  nodes: readonly JsonSchema[],
  root: JsonSchema,
): JsonValue {
  if (value === null || value === '') return value
  if (isSecretSchema(nodes)) return HIDDEN
  if (typeof value === 'string') return SECRET_TEXT.test(value) ? HIDDEN : value
  if (Array.isArray(value)) {
    return value.map((item, index) =>
      withoutSecrets(item, childSchemas(nodes, index, root), root),
    )
  }
  if (typeof value !== 'object') return value
  return Object.fromEntries(
    Object.entries(value).map(([key, item]) => [
      key,
      isSecretName(key) && item !== null && typeof item !== 'boolean'
        ? HIDDEN
        : withoutSecrets(item, childSchemas(nodes, key, root), root),
    ]),
  )
}

/** The value of the setting at `path`, for a person to read. */
export function describeSetting(
  value: JsonValue | undefined,
  path: Path,
  schema: JsonSchema | null,
): string {
  if (value === undefined || value === null) return 'Not set'
  if (value === '') return 'Empty'
  if (typeof value === 'boolean') return value ? 'On' : 'Off'
  const root = schema ?? {}
  let nodes = branches(root, root)
  let secret = isSecretSchema(nodes)
  for (const token of path) {
    nodes = childSchemas(nodes, token, root)
    secret ||= isSecretName(String(token)) || isSecretSchema(nodes)
  }
  if (secret) return HIDDEN
  const shown = withoutSecrets(value, nodes, root)
  return typeof shown === 'string' ? shown : JSON.stringify(shown)
}
