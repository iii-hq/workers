/**
 * From T3 Code (MIT, Copyright (c) 2026 T3 Tools Inc., see `ade/NOTICE`),
 * with limits of our own on length and on commands a formula defines.
 */
import katex from 'katex'

/**
 * Far above any formula. The slowest one of 10,000 characters took nearly a
 * second, and the page stands still for it.
 */
export const MAX_LENGTH = 5_000

/**
 * A formula that defines commands stays text. `maxExpand` counts how often a
 * command is replaced, not how long the text gets, and one that doubles its
 * own text stays under it. `\\` before the name is a line break.
 */
const DEFINES =
  /(?<!\\)(?:\\\\)*\\(?:[egx]?def|let|futurelet|(?:re)?newcommand|providecommand)(?![a-zA-Z@])/

/** In characters, two bytes each: 4 MB in all. */
const MAX_CACHED = 2 * 1024 * 1024
/** Scrolling mounts a reply again; its formulas are set only once. */
const cache = new Map<string, string | null>()
let cached = 0

/** The formula as markup, or null when it can't be set: then show its text. */
export function typeset(tex: string, display: boolean): string | null {
  if (tex.length > MAX_LENGTH || DEFINES.test(tex)) return null
  const key = `${display ? 'display' : 'inline'}:${tex}`
  const hit = cache.get(key)
  if (hit !== undefined) {
    cache.delete(key)
    cache.set(key, hit)
    return hit
  }
  const html = render(tex, display) ?? renderRepaired(tex, display)
  cache.set(key, html)
  cached += key.length + (html?.length ?? 0)
  // The oldest leave first.
  for (const [old, markup] of cache) {
    if (cached <= MAX_CACHED) break
    cache.delete(old)
    cached -= old.length + (markup?.length ?? 0)
  }
  return html
}

function render(tex: string, display: boolean): string | null {
  try {
    return katex.renderToString(tex, {
      displayMode: display,
      // What one sees, and MathML for a screen reader.
      output: 'htmlAndMathml',
      throwOnError: true,
      // No links, pictures, classes, ids, styles or data from a formula.
      trust: false,
      strict: 'ignore',
      // A command that isn't allowed shows its name, in the text's colour.
      errorColor: 'currentColor',
      maxSize: 20,
      maxExpand: 1000,
    })
  } catch {
    return null
  }
}

function renderRepaired(tex: string, display: boolean): string | null {
  const repaired = escapeLiteralPercents(tex)
  return repaired === tex ? null : render(repaired, display)
}

/**
 * Escapes each `%` written right after other text, as in `\text{3.18% yield}`.
 * A `%` at a line start or after whitespace stays a comment. Skips escapes and
 * `\verb` like KaTeX's lexer, in one pass.
 */
export function escapeLiteralPercents(tex: string): string {
  let repaired = ''
  let copied = 0
  let index = 0
  while (index < tex.length) {
    const char = tex[index]
    if (char === '\\') {
      if (tex.startsWith('\\verb', index)) {
        const starred = tex[index + 5] === '*'
        const delimiter = tex[index + (starred ? 6 : 5)]
        if (
          delimiter !== undefined &&
          (starred || !/[*a-zA-Z]/.test(delimiter))
        ) {
          let close = index + (starred ? 7 : 6)
          while (
            close < tex.length &&
            ![delimiter, '\n', '\r'].includes(tex[close])
          ) {
            close++
          }
          // KaTeX rejects a \verb that does not close on its own line.
          if (tex[close] !== delimiter) return tex
          index = close + 1
          continue
        }
      }
      // A control symbol such as `\%` or `\\` is two characters.
      index += 2
    } else if (char === '%' && index > 0 && !/\s/.test(tex[index - 1])) {
      repaired += `${tex.slice(copied, index)}\\%`
      copied = ++index
    } else if (char === '%') {
      const newline = tex.indexOf('\n', index)
      index = newline === -1 ? tex.length : newline + 1
    } else {
      index++
    }
  }
  return copied === 0 ? tex : repaired + tex.slice(copied)
}
