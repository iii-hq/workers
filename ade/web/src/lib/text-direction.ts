/**
 * From T3 Code (packages/shared/src/textDirection.ts at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: only the direction of a plain text. The marks for native text
 * and the reading of Markdown are left out.
 */

export type TextDirection = 'ltr' | 'rtl'

// Hebrew through Arabic Extended-A, their presentation forms, and the
// supplementary right-to-left blocks.
const RTL_LETTER =
  /[\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC\u{10800}-\u{10FFF}\u{1E800}-\u{1EFFF}]/u
const LETTER = /\p{L}/u
const SENTENCE_END =
  /(?<=[.!?؟．！？])(?<!\b(?:e[.．]g|i[.．]e)[.．])[\s\u200B]+|\n+/i
// A slash between right-to-left letters joins words; any other slash is part of a path.
const WORD_SEPARATOR = new RegExp(
  `${/[\s\u200B\u2013\u2014]+/.source}|(?<=${RTL_LETTER.source})/(?=${RTL_LETTER.source})`,
  'u',
)

function majority(
  units: Iterable<TextDirection | undefined>,
  tieDirection?: () => TextDirection | undefined,
): TextDirection | undefined {
  let rtl = 0
  let ltr = 0
  let first: TextDirection | undefined
  for (const direction of units) {
    if (!direction) continue
    first ??= direction
    if (direction === 'rtl') rtl += 1
    else ltr += 1
  }
  if (rtl === ltr) return tieDirection ? tieDirection() : first
  return rtl > ltr ? 'rtl' : 'ltr'
}

function wordDirection(word: string): TextDirection | undefined {
  const letter = LETTER.exec(word)?.[0]
  if (!letter) return undefined
  return RTL_LETTER.test(letter) ? 'rtl' : 'ltr'
}

/**
 * `dir="auto"` misreads Arabic prose that opens with an English term.
 * Each sentence follows its main language by word count, and the text follows most of its
 * sentences, so one long English sentence cannot outvote the Arabic ones around it.
 * Sentence ties use the whole-text word majority, then the first word.
 */
export function textDirection(text: string): TextDirection | undefined {
  if (!RTL_LETTER.test(text)) return LETTER.test(text) ? 'ltr' : undefined
  return majority(
    text
      .split(SENTENCE_END)
      .map((sentence) =>
        majority(sentence.split(WORD_SEPARATOR).map(wordDirection)),
      ),
    () => majority(text.split(WORD_SEPARATOR).map(wordDirection)),
  )
}
