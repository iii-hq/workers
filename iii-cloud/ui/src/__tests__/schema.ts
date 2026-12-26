// The worker's own schemas: `iii-cloud/tests/golden/schemas`, which the worker's tests hold to its code. The fake host
// refuses a call the worker would refuse, so a test can't pass on an input that only the test takes (D-170).
declare global {
  interface ImportMeta {
    glob<T>(files: string, options: { eager: true; import: string }): Record<string, T>
  }
}
type Schema = {
  $ref?: string
  type?: string | string[]
  enum?: unknown[]
  required?: string[]
  properties?: Record<string, Schema>
  additionalProperties?: boolean | Schema
  items?: Schema
  minimum?: number
  allOf?: Schema[]
  anyOf?: Schema[]
  oneOf?: Schema[]
  definitions?: Record<string, Schema>
}
type Golden = { function_id: string; request_schema: Schema; response_schema: Schema }

const goldens = new Map(
  Object.values(
    import.meta.glob<Golden>('../../../tests/golden/schemas/*.json', { eager: true, import: 'default' }),
  ).map((g) => [g.function_id, g]),
)

const typeOf = (v: unknown) =>
  v === null ? 'null' : Array.isArray(v) ? 'array' : Number.isInteger(v) ? 'integer' : typeof v

/** What of `v` does not fit, each with where it is. */
function misfits(v: unknown, s: Schema, root: Schema, at: string): string[] {
  if (s.$ref) return misfits(v, root.definitions?.[s.$ref.split('/').at(-1) ?? ''] ?? {}, root, at)
  const out: string[] = []
  const is = typeOf(v)
  const types = s.type === undefined ? null : [s.type].flat()
  if (types && !types.includes(is) && !(is === 'integer' && types.includes('number')))
    return [`${at} is ${is}, not ${types.join(' or ')}`]
  if (s.enum && !s.enum.includes(v)) out.push(`${at} is ${JSON.stringify(v)}, not one of ${JSON.stringify(s.enum)}`)
  if (s.minimum !== undefined && (v as number) < s.minimum) out.push(`${at} is under ${s.minimum}`)
  for (const all of s.allOf ?? []) out.push(...misfits(v, all, root, at))
  const some = s.anyOf ?? s.oneOf
  if (some && !some.some((one) => !misfits(v, one, root, at).length)) out.push(`${at} fits none of its shapes`)
  if (is === 'array' && s.items) {
    const { items } = s
    out.push(...(v as unknown[]).flatMap((x, i) => misfits(x, items, root, `${at}[${i}]`)))
  }
  if (is === 'object') {
    const o = v as Record<string, unknown>
    for (const name of s.required ?? []) if (o[name] === undefined) out.push(`${at} needs ${name}`)
    for (const [name, x] of Object.entries(o)) {
      if (x === undefined) continue
      const of = s.properties?.[name] ?? s.additionalProperties
      if (of === false) out.push(`${at} has no ${name}`)
      else if (of && of !== true) out.push(...misfits(x, of, root, `${at}.${name}`))
    }
  }
  return out
}

/** Why the worker would refuse `payload`, or would never answer it; nothing for a function of another worker. */
export function unfit(id: string, side: 'request_schema' | 'response_schema', payload: unknown): string[] {
  const schema = goldens.get(id)?.[side]
  if (!schema) return id.startsWith('iii-cloud::') ? [`${id} is no function of the worker`] : []
  // As it goes over the wire: what is undefined does not.
  return misfits(JSON.parse(JSON.stringify(payload ?? {})), schema, schema, id)
}
