/**
 * Whether a setting may hold a secret, so a surface other than the worker's
 * own form does not print it. Says yes when in doubt about a name: a hidden
 * harmless value costs less than a shown key.
 */

import type { JsonSchema } from '../../tabs/WorkersTab/api'
import type { Path } from './path'
import { resolveSchema } from './ref-resolver'

const SECRET_NAME =
  /(^|[_-])(key|keys|token|secret|secrets|password|passwords|passphrase|credential|credentials|authorization|cookie)$|^tokens$/i

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** `apiKey` and `api_key` name the same thing. */
function isSecretName(name: string): boolean {
  return SECRET_NAME.test(name.replace(/([a-z0-9])([A-Z])/g, '$1_$2'))
}

export function isSecretSetting(root: JsonSchema | null, path: Path): boolean {
  if (path.some((token) => isSecretName(String(token)))) return true
  if (!root) return false
  let nodes: JsonSchema[] = [root]
  for (const token of path) {
    nodes = nodes.flatMap((node) => children(node, String(token), root))
  }
  return nodes.some((node) => holdsSecret(node, root, new Set()))
}

/** The schema and every branch it may take, references resolved. */
function branches(schema: JsonSchema, root: JsonSchema): JsonSchema[] {
  const resolved = resolveSchema(schema, { root })
  const nested = [resolved.oneOf, resolved.anyOf, resolved.allOf]
    .filter(Array.isArray)
    .flat()
    .filter(isObject)
  return [resolved, ...nested.map((node) => resolveSchema(node, { root }))]
}

function children(
  schema: JsonSchema,
  key: string,
  root: JsonSchema,
): JsonSchema[] {
  return branches(schema, root).flatMap((node) => {
    const named = isObject(node.properties) ? node.properties[key] : undefined
    const child = named ?? node.additionalProperties
    return isObject(child) ? [child] : []
  })
}

function holdsSecret(
  schema: JsonSchema,
  root: JsonSchema,
  seen: Set<unknown>,
): boolean {
  if (seen.has(schema)) return false
  seen.add(schema)
  return branches(schema, root).some((node) => {
    if (node.writeOnly === true || node.format === 'password') return true
    const properties = isObject(node.properties) ? node.properties : {}
    if (Object.keys(properties).some(isSecretName)) return true
    return [
      ...Object.values(properties),
      node.additionalProperties,
      node.items,
    ].some((child) => isObject(child) && holdsSecret(child, root, seen))
  })
}
