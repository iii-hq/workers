import { type TextRange, UNSPACED, WORD, wordsOf } from '@/lib/phrase-words'
import type { Dictated, Heard } from '@/lib/skill-phrases'

/**
 * The dictated words of a draft, each as it was written. A word typed beside
 * one changes nothing about it. One with other letters than it was written
 * with is typed, until it has them again.
 */
export interface Spoken extends Dictated {
  written: string
}

/** `start` to `oldEnd` of the text before became `start` to `newEnd`. */
export interface Change {
  start: number
  oldEnd: number
  newEnd: number
}

const UNSPACED_LETTERS = new RegExp(UNSPACED, 'gu')
const isLetter = (char: string | undefined) =>
  char !== undefined && WORD.test(char) && !UNSPACED.test(char)
const isInWord = (text: string, at: number) =>
  isLetter(text[at - 1]) && isLetter(text[at])

const overlap = (a: TextRange, b: TextRange) =>
  a.start < b.end && a.end > b.start
const byPlace = (a: TextRange, b: TextRange) => a.start - b.start

/** The whole words that `start` to `end` has a part of. In a script without
 *  spaces each letter is one. */
function wordsIn(text: string, { start, end }: TextRange): TextRange[] {
  let from = start
  let to = end
  while (isInWord(text, from)) from -= 1
  while (isInWord(text, to)) to += 1
  const part = text.slice(from, to)
  const letters = [...part.matchAll(UNSPACED_LETTERS)].map(
    ({ 0: letter, index }) => ({ start: index, end: index + letter.length }),
  )
  return [...wordsOf(part), ...letters]
    .map((word) => ({ start: from + word.start, end: from + word.end }))
    .sort(byPlace)
}

/** `spoken` with `words` in it, in place of what they overlap. */
const withWords = (spoken: readonly Spoken[], words: readonly Spoken[]) =>
  [
    ...spoken.filter((word) => !words.some((other) => overlap(word, other))),
    ...words,
  ].sort(byPlace)

/** `spoken`, once `place` of the draft was dictated. */
export const dictate = (
  spoken: readonly Spoken[],
  text: string,
  place: TextRange,
  heard: Heard,
): Spoken[] =>
  withWords(
    spoken,
    wordsIn(text, place).map(({ start, end }) => ({
      start,
      end,
      heard,
      written: text.slice(start, end),
    })),
  )

/** The ranges that a change took letters from, or wrote into. */
export const touchedBy = <T extends TextRange>(
  { start, oldEnd }: Change,
  ranges: readonly T[],
): T[] => ranges.filter((range) => range.start < oldEnd && range.end > start)

/** Places in the text after a change, without those that nothing is left of. */
export function moveRanges<T extends TextRange>(
  ranges: readonly T[],
  { start, oldEnd, newEnd }: Change,
): T[] {
  const shift = newEnd - oldEnd
  return ranges
    .map((range) => ({
      ...range,
      start:
        range.start < start
          ? range.start
          : Math.max(range.start, oldEnd) + shift,
      end: range.end > oldEnd ? range.end + shift : Math.min(range.end, start),
    }))
    .filter((range) => range.end > range.start)
}

/** A word whose first or last letter was taken away, once the text has it as it
 *  was written again. */
function whole(word: Spoken, text: string): Spoken {
  const { start, end, written } = word
  if (end - start >= written.length) return word
  for (let from = end - written.length; from <= start; from += 1) {
    if (from >= 0 && text.startsWith(written, from))
      return { ...word, start: from, end: from + written.length }
  }
  return word
}

/** `spoken` after a change that made the draft `text`. `moved`: words that the
 *  same edit took out or wrote anew, and that are looked for in what it put in. */
export function followSpoken(
  spoken: readonly Spoken[],
  change: Change,
  text: string,
  moved: readonly Spoken[] = [],
): Spoken[] {
  const kept = moveRanges(spoken, change).map((word) => whole(word, text))
  if (moved.length === 0) return kept
  const left = [...moved]
  const place = { start: change.start, end: change.newEnd }
  const found = wordsIn(text, place).flatMap((word) => {
    const written = text.slice(word.start, word.end)
    const at = left.findIndex((each) => each.written === written)
    const isKept = kept.some(
      (each) => each.start === word.start && each.end === word.end,
    )
    return at < 0 || isKept ? [] : [{ ...left.splice(at, 1)[0], ...word }]
  })
  return withWords(kept, found)
}

/** What of `text` is dictated as it stands: words of one dictation in a piece,
 *  as far as nothing typed is between them. */
export function dictatedIn(
  text: string,
  spoken: readonly Spoken[],
): Dictated[] {
  const pieces: Dictated[] = []
  for (const { start, end, heard, written } of spoken) {
    const isWhole = !isInWord(text, start) && !isInWord(text, end)
    if (!isWhole || text.slice(start, end) !== written) continue
    const last = pieces[pieces.length - 1]
    if (last?.heard === heard && !WORD.test(text.slice(last.end, start))) {
      last.end = end
    } else {
      pieces.push({ start, end, heard })
    }
  }
  return pieces
}
