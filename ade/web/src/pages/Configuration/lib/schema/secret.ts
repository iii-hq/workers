/**
 * A setting's value as text for a surface other than the worker's own form,
 * without the secrets in it. Hides when in doubt: a hidden harmless value
 * costs less than a shown key.
 */

import type { JsonSchema, JsonValue } from '../../tabs/WorkersTab/api'
import type { Path } from './path'
import { schemaAt } from './ref-resolver'

export const HIDDEN = 'Hidden'

/** Words that name a secret, as a whole word of the setting's name. */
const SECRET_WORD =
  /(^|_)((api|access|secret|private)_?keys?|keys?|[a-z]*(token|secrets?|password|passwd)|pass|pwd|passwords|passphrase|credentials?|auth|authorization|bearer|cookies?|pem|dsn|connection_string)(_|$)/i
/** `max_tokens` is a number; a list of tokens is not. */
const TOKENS = /(^|_)(access|refresh|api|auth|bearer)_tokens$|^tokens$/i
/** `scheme://user:password@host`, a signed address, a login, a PEM block. */
const SECRET_TEXT =
  /:\/\/[^/\s]*@|(\b|_)(sig|signature)=|\bbearer\s+\S|-----BEGIN/i
/** The names in `?access_token=…&page=2`, `password: …` or `--api-key …`. */
const NAMED_VALUE = /([\w.[\]-]{1,64})["']?\s*[=:]|(--[\w-]{1,64})\s+(?=\S)/g
/** The machine in an address: `http://auth:3000` names no secret. */
const HOST = /:\/\/[\w.-]+(?=(?::\d+)?(?:[/?#\s"',]|$))(?!\S*@)/g

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** `apiKey`, `APIKey` and `api-key` name the same thing. */
function isSecretName(name: string): boolean {
  const words = name
    .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
    .replace(/([A-Z])([A-Z][a-z])/g, '$1_$2')
    .replace(/[^A-Za-z0-9]+/g, '_')
  return SECRET_WORD.test(name) || SECRET_WORD.test(words) || TOKENS.test(words)
}

/** An address inside an address has its `=` and `_` written as `%3D`, `%5F`. */
function decoded(text: string): string {
  return text.replace(/%[0-7][0-9a-f]/gi, (code) =>
    String.fromCharCode(Number.parseInt(code.slice(1), 16)),
  )
}

function isSecretText(value: string): boolean {
  return [value, decoded(value)].some(
    (text) =>
      SECRET_TEXT.test(text) ||
      [...text.replace(HOST, '://').matchAll(NAMED_VALUE)].some(
        ([, name, flag]) => isSecretName(name ?? flag),
      ),
  )
}

/** `--api-key` in a list of arguments: the next one is the key. */
function isSecretFlag(item: JsonValue | undefined): boolean {
  return (
    typeof item === 'string' && /^--?[\w-]+$/.test(item) && isSecretName(item)
  )
}

function refTarget(
  { $ref }: JsonSchema,
  root: JsonSchema,
): JsonSchema | undefined {
  if (typeof $ref !== 'string') return undefined
  return $ref === '#' ? root : schemaAt($ref, root)
}

/**
 * The schema and every branch it may take, whether it applies now or not,
 * however deep, and what each `$ref` points to. Each as written: merged, a
 * reference and what stands beside it would hide parts of each other.
 */
function branches(
  schema: JsonSchema,
  root: JsonSchema,
  seen = new Set<unknown>(),
): JsonSchema[] {
  if (seen.has(schema)) return []
  seen.add(schema)
  const nested = [
    schema.oneOf,
    schema.anyOf,
    schema.allOf,
    [schema.then, schema.else, refTarget(schema, root)],
  ]
    .filter(Array.isArray)
    .flat()
    .filter(isObject)
  return [schema, ...nested.flatMap((node) => branches(node, root, seen))]
}

function isSecretSchema(nodes: readonly JsonSchema[]): boolean {
  return nodes.some(
    (node) => node.writeOnly === true || node.format === 'password',
  )
}

/** Undefined for a pattern this browser cannot read. */
function matches(pattern: string, name: string): boolean | undefined {
  for (const flags of ['u', '']) {
    try {
      return new RegExp(pattern, flags).test(name)
    } catch {
      // `u` refuses escapes like `\-` that others write.
    }
  }
}

/** By name and by pattern; `additionalProperties` is for what neither has. */
function namedSchemas(node: JsonSchema, name: string): unknown[] {
  const { properties, patternProperties } = node
  const found: unknown[] = []
  let unsure = false
  if (isObject(properties) && Object.hasOwn(properties, name)) {
    found.push(properties[name])
  }
  if (isObject(patternProperties)) {
    for (const [pattern, schema] of Object.entries(patternProperties)) {
      const match = matches(pattern, name)
      unsure ||= match === undefined
      if (match !== false) found.push(schema)
    }
  }
  // Either may be the one that says secret.
  if (unsure || found.length === 0) found.push(node.additionalProperties)
  return found
}

function childSchemas(
  nodes: readonly JsonSchema[],
  token: string | number,
  root: JsonSchema,
): JsonSchema[] {
  // One for all: a schema that holds itself would else double at each level.
  const seen = new Set<unknown>()
  return nodes.flatMap((node) => {
    const children =
      typeof token === 'number'
        ? [node.items, node.prefixItems, node.additionalItems].flat()
        : namedSchemas(node, token)
    return children
      .filter(isObject)
      .flatMap((child) => branches(child, root, seen))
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
  if (typeof value === 'string') return isSecretText(value) ? HIDDEN : value
  if (Array.isArray(value)) {
    return value.map((item, index) =>
      isSecretFlag(value[index - 1]) && !/^--[\w-]+$/.test(String(item))
        ? HIDDEN
        : withoutSecrets(item, childSchemas(nodes, index, root), root),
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
