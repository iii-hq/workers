/**
 * The worker's own schemas (tests/golden/schemas): what the app sends and what
 * these tests answer in the worker's place is held against them, so that a
 * test never passes on a shape the worker doesn't have.
 */
import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Json } from './world'

/** Written by another branch of this worker: its schema is not the one here yet. */
const SOON = new Set(['iii-cloud::handoff', 'iii-cloud::handoffs'])

interface Golden {
  request_schema: Json
  response_schema: Json
}
const read = new Map<string, Golden | null>()
export function golden(fn: string): Golden | null {
  let found = read.get(fn)
  if (found === undefined) {
    const path = join(import.meta.dirname, '../../tests/golden/schemas', `${fn.replaceAll('::', '.')}.json`)
    found = !SOON.has(fn) && existsSync(path) ? (JSON.parse(readFileSync(path, 'utf8')) as Golden) : null
    read.set(fn, found)
  }
  return found
}

const typeOf = (v: unknown): string =>
  v === null ? 'null' : Array.isArray(v) ? 'array' : Number.isInteger(v) ? 'integer' : typeof v

/** Where a value isn't what a schema says; empty: it is. `known`: a property the schema doesn't name is a mistake too. */
export function misfits(value: unknown, schema: Json, known: boolean, root: Json = schema, at = ''): string[] {
  const ref = schema.$ref as string | undefined
  if (ref) return misfits(value, (root.definitions as Json)[ref.split('/').pop() as string] as Json, known, root, at)
  for (const all of (schema.allOf as Json[]) ?? []) {
    const wrong = misfits(value, all, known, root, at)
    if (wrong.length) return wrong
  }
  const any = (schema.anyOf ?? schema.oneOf) as Json[] | undefined
  if (any) {
    const tries = any.map((s) => misfits(value, s, known, root, at))
    return tries.some((t) => t.length === 0) ? [] : [`${at || 'it'} is ${JSON.stringify(value)}`]
  }
  const types = schema.type === undefined ? null : ([] as string[]).concat(schema.type as string)
  const type = typeOf(value)
  if (types && !types.includes(type) && !(type === 'integer' && types.includes('number')))
    return [`${at || 'it'} is ${type}, not ${types.join(' or ')}`]
  if (schema.enum && !(schema.enum as unknown[]).includes(value)) return [`${at} is ${JSON.stringify(value)}`]
  if (type === 'array' && schema.items)
    return (value as unknown[]).flatMap((v, i) => misfits(v, schema.items as Json, known, root, `${at}[${i}]`))
  if (type !== 'object') return []
  const o = value as Json
  const properties = (schema.properties ?? {}) as Record<string, Json>
  const out = ((schema.required as string[]) ?? [])
    .filter((k) => o[k] === undefined)
    .map((k) => `${at}.${k} is missing`)
  for (const [k, v] of Object.entries(o)) {
    if (properties[k]) out.push(...misfits(v, properties[k], known, root, `${at}.${k}`))
    else if (known && schema.properties) out.push(`${at}.${k} is unknown`)
  }
  return out
}
