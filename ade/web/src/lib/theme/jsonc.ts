/**
 * JSON as VS Code writes it: with comments and commas after the last entry.
 * Both are blanked out, never inside a string, and the rest goes through
 * `JSON.parse`, so what comes back is data and nothing else.
 */
export function parseJsonc(text: string): unknown {
  const out: string[] = []
  /** Where in `out` the last comma is, while only blanks came after it. */
  let comma = -1
  // A byte order mark is no part of the data.
  let at = text.startsWith('\uFEFF') ? 1 : 0
  while (at < text.length) {
    const one = text[at]
    if (one === '"') {
      const start = at
      at += 1
      while (at < text.length && text[at] !== '"') {
        at += text[at] === '\\' ? 2 : 1
      }
      at += 1
      out.push(text.slice(start, at))
      comma = -1
    } else if (one === '/' && text[at + 1] === '/') {
      const end = text.indexOf('\n', at)
      at = end < 0 ? text.length : end
    } else if (one === '/' && text[at + 1] === '*') {
      const end = text.indexOf('*/', at + 2)
      at = end < 0 ? text.length : end + 2
      out.push(' ')
    } else {
      if ((one === '}' || one === ']') && comma >= 0) out[comma] = ' '
      if (one === ',') comma = out.length
      else if (!/\s/.test(one)) comma = -1
      out.push(one)
      at += 1
    }
  }
  return JSON.parse(out.join(''))
}
