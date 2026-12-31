/** A provider's tool names take no `::`; iii's function ids are made of them. */
export const toWire = (id: string): string => id.replaceAll('::', '__')
export const fromWire = (name: string): string => name.replaceAll('__', '::')

/**
 * The start of a string field in JSON that is still arriving: `{"title":"Bak` has a `title` of `Bak`. Null until
 * the field begins.
 */
export function partialString(json: string, field: string): string | null {
  const start = new RegExp(`"${field}"\\s*:\\s*"`).exec(json)
  if (!start) return null
  let out = ''
  for (let i = start.index + start[0].length; i < json.length; i++) {
    const c = json[i]
    if (c === '"') return out
    if (c !== '\\') {
      out += c
      continue
    }
    const next = json[++i]
    if (next === undefined) return out
    if (next === 'u') {
      const code = json.slice(i + 1, i + 5)
      if (code.length < 4) return out
      out += String.fromCharCode(Number.parseInt(code, 16))
      i += 4
    } else out += { n: '\n', t: '\t', r: '\r', b: '\b', f: '\f' }[next] ?? next
  }
  return out
}
