/**
 * Whether a text can hold a formula at all. Most can't, and those are neither
 * read for math nor make the console load anything for it.
 *
 * From T3 Code (MIT, Copyright (c) 2026 T3 Tools Inc., see `ade/NOTICE`).
 */
export function mayContainMath(text: string): boolean {
  return (
    mayContainDollarMath(text) ||
    text.includes('\\(') ||
    text.includes('\\[') ||
    /(?:(?<!`)`{3,}|(?<!~)~{3,})[ \t]*math\b/.test(text)
  )
}

/**
 * A `$` formula needs a closing `$` (or the second `$` of `$$`) on its line,
 * not right after a space. So prices and `$HOME` are passed over.
 */
function mayContainDollarMath(text: string): boolean {
  let previous = text.indexOf('$')
  while (previous !== -1) {
    const next = text.indexOf('$', previous + 1)
    if (next === -1) break
    if (
      text[next - 1] !== ' ' &&
      !/[\r\n]/.test(text.slice(previous + 1, next))
    ) {
      return true
    }
    previous = next
  }
  return false
}
