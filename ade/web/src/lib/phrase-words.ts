/**
 * What a word is, for finding the phrases of skills: whatever the capitals and
 * accents, in its English forms, and in scripts that write no spaces.
 */

export interface TextRange {
  start: number
  end: number
}

/** Shorter than this, a phrase would light up all the time. */
export const MIN_CHARS = 3

/** A letter, digit or mark: what a word is made of. */
export const WORD = /[\p{L}\p{N}\p{M}]/u
const WORDS = /[\p{L}\p{N}\p{M}]+(?:['’][\p{L}\p{N}\p{M}]+)*/gu
const LATIN = /^[a-z]+$/
/** Scripts that write words without spaces between them. */
export const UNSPACED =
  /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}ー]/u
const SPACED_PART =
  /[^\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}ー]+/gu

/** Lower case without accents, so that "Überwache" is "uberwache". */
function plain(word: string): string {
  return word
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/’/g, "'")
}

export interface Word extends TextRange {
  plain: string
}

/** The words of `text` that spaces part. "babysitして" has one, "babysit". */
export function wordsOf(text: string): Word[] {
  const words: Word[] = []
  const add = (word: string, start: number) =>
    words.push({ start, end: start + word.length, plain: plain(word) })
  for (const { 0: run, index } of text.matchAll(WORDS)) {
    if (!UNSPACED.test(run)) add(run, index)
    else {
      for (const part of run.matchAll(SPACED_PART)) {
        add(part[0], index + part.index)
      }
    }
  }
  return words
}

const VOWEL = /[aeiou]/

/**
 * Whether `word` is `base` with an English ending: -s, -es, -ed or -ing.
 * "babysat" and "babysitter" are other words.
 */
export function isFormOf(word: string, base: string): boolean {
  if (word === base) return true
  if (base.length < MIN_CHARS || !LATIN.test(base) || !LATIN.test(word)) {
    return false
  }
  const last = base[base.length - 1]
  const before = base[base.length - 2]
  if (last === 'y' && !VOWEL.test(before)) {
    const stem = base.slice(0, -1)
    return [`${stem}ies`, `${stem}ied`, `${base}ing`].includes(word)
  }
  if (last === 'e') {
    // "seeing", but "merging".
    const stem = /[eoy]/.test(before) ? base : base.slice(0, -1)
    return [`${base}s`, `${base}d`, `${stem}ing`].includes(word)
  }
  const forms = [`${base}ed`, `${base}ing`]
  // "watch" takes -es, "babysit" -s; nobody writes "watchs".
  forms.push(/(?:s|x|z|ch|sh)$/.test(base) ? `${base}es` : `${base}s`)
  // "babysitting": one vowel and one consonant double the last letter.
  if (
    !VOWEL.test(last) &&
    !/[wxy]/.test(last) &&
    VOWEL.test(before) &&
    !VOWEL.test(base[base.length - 3])
  ) {
    forms.push(`${base}${last}ed`, `${base}${last}ing`)
  }
  return forms.includes(word)
}

let segmenter: Intl.Segmenter | null | undefined
/** Whether a word starts at `start` and one ends at `end`, as the browser
 *  parts them. Without its help any place will do. */
export function wordLimits(text: string, start: number, end: number): boolean {
  if (segmenter === undefined) {
    segmenter =
      typeof Intl !== 'undefined' && 'Segmenter' in Intl
        ? new Intl.Segmenter(undefined, { granularity: 'word' })
        : null
  }
  if (!segmenter) return true
  // The words around are enough, and a long text stays cheap.
  const from = Math.max(0, start - 20)
  const limits = new Set([0])
  for (const part of segmenter.segment(text.slice(from, end + 20))) {
    limits.add(part.index).add(part.index + part.segment.length)
  }
  return limits.has(start - from) && limits.has(end - from)
}
