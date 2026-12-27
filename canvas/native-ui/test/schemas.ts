/**
 * The worker's schemas, from ../../tests/golden/schemas: what it takes and
 * what it answers. A call of the app with a field it doesn't know fails here
 * as it does there, and so does a made-up answer that isn't one of its own.
 */
import { readFileSync } from 'node:fs'

type Schema = { [key: string]: unknown }
interface Golden {
  request_schema: Schema
  response_schema: Schema
}

const read = new Map<string, Golden>()
const golden = (fn: string): Golden => {
  const known = read.get(fn)
  if (known) return known
  const url = new URL(`../../tests/golden/schemas/${fn.replaceAll('::', '.')}.json`, import.meta.url)
  const one = JSON.parse(readFileSync(url, 'utf8')) as Golden
  read.set(fn, one)
  return one
}

const kindOf = (v: unknown) => (v === null ? 'null' : Array.isArray(v) ? 'array' : typeof v)
const isKind = (v: unknown, kind: string) =>
  kind === 'integer' ? Number.isInteger(v) : kind === kindOf(v) || (kind === 'object' && kindOf(v) === 'object')

/** What is wrong with `v`, or an empty list. `closed`: a field the schema doesn't have is wrong everywhere. */
function wrong(v: unknown, schema: unknown, root: Schema, at: string, closed: boolean): string[] {
  if (typeof schema !== 'object' || schema === null) return schema === false ? [`${at} is not allowed`] : []
  const s = schema as Schema
  if (typeof s.$ref === 'string') {
    const name = s.$ref.replace('#/definitions/', '')
    return wrong(v, (root.definitions as Schema)[name], root, at, closed)
  }
  const either = (s.anyOf ?? s.oneOf) as unknown[] | undefined
  if (either) {
    const all = either.map((one) => wrong(v, one, root, at, closed))
    return all.find((one) => !one.length) ?? all.sort((a, b) => a.length - b.length)[0]
  }
  if (s.allOf) return (s.allOf as unknown[]).flatMap((one) => wrong(v, one, root, at, closed))
  const kinds = s.type === undefined ? [] : [s.type].flat().map(String)
  if (kinds.length && !kinds.some((kind) => isKind(v, kind)))
    return [`${at} is ${kindOf(v)}, not ${kinds.join(' or ')}`]
  if (s.enum && !(s.enum as unknown[]).includes(v)) return [`${at} is ${JSON.stringify(v)}, not one of ${s.enum}`]
  if (typeof s.minimum === 'number' && typeof v === 'number' && v < s.minimum) return [`${at} is under ${s.minimum}`]
  if (Array.isArray(v)) return v.flatMap((one, i) => wrong(one, s.items, root, `${at}[${i}]`, closed))
  if (kindOf(v) !== 'object' || !s.properties) return []
  const [has, knows] = [v as Schema, s.properties as Schema]
  return [
    ...((s.required ?? []) as string[]).filter((k) => has[k] === undefined).map((k) => `${at}.${k} is missing`),
    ...Object.entries(has).flatMap(([k, one]) =>
      one === undefined
        ? []
        : k in knows
          ? wrong(one, knows[k], root, `${at}.${k}`, closed)
          : closed || s.additionalProperties === false
            ? [`${at}.${k} is not a field`]
            : [],
    ),
  ]
}

/** Why the worker would refuse this call, or ''. */
export const refusal = (fn: string, payload: unknown): string =>
  wrong(payload, golden(fn).request_schema, golden(fn).request_schema, fn, true).join('; ')

/** Why this isn't an answer (or an event) of the worker, or ''. */
export const madeUp = (fn: string, answer: unknown): string =>
  wrong(answer, golden(fn).response_schema, golden(fn).response_schema, fn, true).join('; ')
