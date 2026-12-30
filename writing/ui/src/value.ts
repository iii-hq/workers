/** Reads and changes the saved entry. What this page doesn't know stays as it is. */
import type { JsonValue } from '@iii-dev/console-ui'

export type JsonObject = { [key: string]: JsonValue }
export type Path = readonly string[]

export function asObject(value: JsonValue | undefined): JsonObject {
  return value !== null && typeof value === 'object' && !Array.isArray(value) ? value : {}
}

export function at(root: JsonValue | undefined, path: Path): JsonValue | undefined {
  return path.reduce<JsonValue | undefined>((value, key) => asObject(value)[key], root)
}

/** What a text field shows. A number that was saved as text stays visible. */
export function textAt(root: JsonValue, path: Path): string {
  const value = at(root, path)
  return typeof value === 'string' || typeof value === 'number' ? String(value) : ''
}

/** `undefined` removes the key, and every parent that is empty then. */
export function put(root: JsonValue | undefined, path: Path, value: JsonValue | undefined): JsonObject {
  const [key, ...rest] = path
  const next = { ...asObject(root) }
  if (rest.length > 0) {
    const child = put(next[key], rest, value)
    if (Object.keys(child).length > 0) next[key] = child
    else delete next[key]
  } else if (value === undefined) delete next[key]
  else next[key] = value
  return next
}

/** The worker reads blank text as none, so it isn't saved either. */
export function putText(root: JsonValue, path: Path, text: string): JsonObject {
  return put(root, path, text.trim() ? text : undefined)
}

/** What isn't a number is kept, so the host can say what is wrong with it. */
export function putNumber(root: JsonValue, path: Path, text: string): JsonObject {
  // Only whole numbers: "7." read as 7 would lose its dot while someone types.
  return /^\s*-?\d+\s*$/.test(text) ? put(root, path, Number(text)) : putText(root, path, text)
}

/** The host's message for a field, or for something in it. */
export function errorAt(errors: ReadonlyMap<string, string> | undefined, path: Path): string | undefined {
  const pointer = `/${path.map((key) => key.replaceAll('~', '~0').replaceAll('/', '~1')).join('/')}`
  for (const [where, message] of errors ?? []) {
    if (where === pointer || where.startsWith(`${pointer}/`)) return message
  }
  return undefined
}

/** The default the worker published for a field. */
export function defaultOf(schema: Record<string, unknown> | null, key: string): JsonValue | undefined {
  const properties = schema?.properties as Record<string, { default?: JsonValue }> | undefined
  return properties?.[key]?.default
}
