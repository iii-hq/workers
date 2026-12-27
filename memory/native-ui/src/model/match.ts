/** Finding words in a text without taking it apart: there can be thousands, and long ones. */

/** From where to where, in the text. */
export type Span = readonly [number, number]

const PART = /[\p{L}\p{N}]/u
/** Whether there is a letter or a digit at `i`. */
function part(text: string, i: number): boolean {
  const c = text.charCodeAt(i)
  if (c < 128) return (c >= 97 && c <= 122) || (c >= 48 && c <= 57) || (c >= 65 && c <= 90)
  return PART.test(text.charAt(i))
}

/** Where `word` is a word of `text`; or, `begins`, the words it begins. The same case in both. */
export function spans(text: string, word: string, begins = false, most = Number.POSITIVE_INFINITY): Span[] {
  const out: Span[] = []
  for (let i = text.indexOf(word); i >= 0 && out.length < most; i = text.indexOf(word, i + 1)) {
    if (part(text, i - 1)) continue
    let end = i + word.length
    if (begins) while (part(text, end)) end++
    else if (part(text, end)) continue
    out.push([i, end])
  }
  return out
}

/** Whether `word` is a word of `text`; or begins one. */
export const holds = (text: string, word: string, begins = false): boolean => spans(text, word, begins, 1).length > 0
