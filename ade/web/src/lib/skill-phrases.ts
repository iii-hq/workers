/**
 * Finds the phrases of skills in what a person writes ("babysit this PR"). It
 * knows nothing of a composer: text goes in, places come out. Whose words they
 * are, what is lit and what goes along with the message is the caller's.
 */
import {
  isFormOf,
  MIN_CHARS,
  type TextRange,
  UNSPACED,
  WORD,
  type Word,
  wordLimits,
  wordsOf,
} from './phrase-words'
import { quotedRanges } from './quoted-ranges'

/** Phrases as the person or the skill's file has them. */
export interface PhrasedSkill {
  id: string
  phrases: readonly string[]
  /** The person chose these phrases: the skill goes along by itself. Anybody
   *  else's are an offer. */
  own: boolean
}

export interface PhraseMatch extends TextRange {
  /** One: that skill. Several share the phrase, and the person has to pick. */
  skills: string[]
  /** It goes along unless the person takes it back. */
  sure: boolean
}

/** What the recogniser heard in one dictation, read once: the draft asks for
 *  the same words at each key. */
export interface Heard {
  id: number
  text: string
  words: readonly Word[]
  withoutGaps: string
  /** What was asked before, and the answer. */
  answers: Map<string, boolean>
}

const withoutGaps = (text: string) => text.toLowerCase().replace(/[\s-]/g, '')

let dictations = 0
export function heardAs(text: string): Heard {
  dictations += 1
  return {
    id: dictations,
    text,
    words: wordsOf(text),
    withoutGaps: withoutGaps(text),
    answers: new Map(),
  }
}

/** A dictated piece of the text, and what was really heard there. */
export interface Dictated extends TextRange {
  heard: Heard
}

const MAX_CHARS = 60
const MAX_WORDS = 8
const MAX_PER_SKILL = 20

/** Characters that tie a word to its neighbour, as in `babysit-pr`, `a/b`. */
const TIES = /[-_/\\@#$~+=&%*:.]/

/** Whether the words from `start` to `end` stand for themselves, and are not
 *  a piece of a name, a path or an address. */
function standsAlone(text: string, start: number, end: number): boolean {
  const before = text[start - 1] ?? ''
  const after = text[end] ?? ''
  if (WORD.test(before) && !UNSPACED.test(before + text[start])) return false
  if (WORD.test(after) && !UNSPACED.test(after + text[end - 1])) return false
  const dots = before === '.' && text[start - 2] === '.'
  if (TIES.test(before) && !dots && !isMarkup(text, start - 1, -1)) return false
  if (!TIES.test(after)) return true
  // "babysit." and "babysit:" end a sentence, "babysit.ts" is a name.
  if (/[.:]/.test(after)) {
    const next = text[end + 1] ?? ''
    return !WORD.test(next) && !/[/\\]/.test(next)
  }
  return isMarkup(text, end, 1)
}

/** `**babysit**` and `_babysit_`: stars and lines around words are emphasis. */
function isMarkup(text: string, at: number, step: 1 | -1): boolean {
  let i = at
  while (text[i] === '*' || text[i] === '_') i += step
  return i !== at && !/[^\s.,;:!?()]/.test(text[i] ?? '')
}

/** Words in one, for dictated text. Only the last may have another ending. */
interface Joined {
  letters: string
  last: string
}

const joinedOf = (words: readonly string[]): Joined => ({
  letters: words.join(''),
  last: words[words.length - 1] ?? '',
})

interface Phrase {
  words: string[]
  joined: Joined
  /** What stands before each word: a space, or the hyphen of "follow-up". */
  gaps: string[]
  id: string
}

/** What can be looked for at once: the person's phrases, or all others. */
interface Phrases {
  /** By the first two letters, which every form of a word keeps. */
  starts: Map<string, Phrase[]>
  /** In scripts without spaces: looked for as they are. */
  unspaced: { text: string; id: string }[]
}

/** The phrases of all skills, read once. */
export interface PhraseIndex {
  own: Phrases
  offered: Phrases
}

const startOf = (word: string) => word.slice(0, 2)

/** The usable phrases of a list: strings of a sensible length, each once. */
export function usablePhrases(list: unknown): string[] {
  if (!Array.isArray(list)) return []
  const phrases = new Map<string, string>()
  for (const entry of list) {
    if (typeof entry !== 'string') continue
    const phrase = entry.replace(/\s+/g, ' ').trim()
    const unspaced = UNSPACED.test(phrase)
    const chars = [...phrase].length
    if (chars < (unspaced ? 2 : MIN_CHARS) || chars > MAX_CHARS) continue
    // "c++" or "@me" would light up every bare "c" and "me".
    if (!WORD.test(phrase[0]) || !WORD.test(phrase[phrase.length - 1])) continue
    const words = wordsOf(phrase)
    if (!unspaced && (words.length === 0 || words.length > MAX_WORDS)) continue
    const key = unspaced ? phrase : words.map((word) => word.plain).join(' ')
    if (!phrases.has(key)) phrases.set(key, phrase)
    if (phrases.size === MAX_PER_SKILL) break
  }
  return [...phrases.values()]
}

/** Reads the phrases of all skills. Keep it: only a changed list needs another. */
export function indexPhrases(skills: readonly PhrasedSkill[]): PhraseIndex {
  const empty = (): Phrases => ({ starts: new Map(), unspaced: [] })
  const index: PhraseIndex = { own: empty(), offered: empty() }
  for (const { id, phrases, own } of skills) {
    const { starts, unspaced } = own ? index.own : index.offered
    for (const phrase of usablePhrases(phrases)) {
      if (UNSPACED.test(phrase)) {
        unspaced.push({ text: phrase.toLowerCase(), id })
        continue
      }
      const found = wordsOf(phrase)
      const words = found.map((word) => word.plain)
      const gaps = found.map((word, n) =>
        phrase.slice(found[n - 1]?.end ?? word.start, word.start).trim(),
      )
      const start = startOf(words[0])
      const read = { words, joined: joinedOf(words), gaps, id }
      starts.set(start, [...(starts.get(start) ?? []), read])
    }
  }
  return index
}

/**
 * The phrases in `text`, in order and never over each other. The person's own
 * go first, then the longest. Nothing in `leaveOut` counts (pasted text, cites,
 * chips), nor what is quoted or code. `present`: skills the message already has,
 * so a phrase of theirs asks for nothing more. `takenBack`: the person doesn't want
 * them. Of several skills with one phrase the others are still only offered then.
 * `dictated`: there "baby sit" is "babysit", and a phrase has to have been heard:
 * the clean-up may have written it.
 */
export function findPhrases(
  text: string,
  index: PhraseIndex,
  {
    leaveOut = [],
    present,
    takenBack,
    dictated = [],
  }: {
    leaveOut?: readonly TextRange[]
    present?: ReadonlySet<string>
    takenBack?: ReadonlySet<string>
    dictated?: readonly Dictated[]
  } = {},
): PhraseMatch[] {
  const sources = [index.own, index.offered].filter(
    ({ starts, unspaced }) => starts.size > 0 || unspaced.length > 0,
  )
  if (sources.length === 0 || !text.trim()) return []
  const words = wordsOf(text)
  let out = inOrder([...quotedRanges(text), ...leaveOut])
  const matches: PhraseMatch[] = []
  for (const phrases of sources) {
    const own = phrases === index.own
    const found = longest(
      [
        ...candidates(text, words, phrases).filter((written) =>
          dictated.every((piece) => wasHeard(text, written, piece)),
        ),
        ...dictated.flatMap((piece) => spoken(text, words, piece, phrases)),
      ],
      out,
    )
    for (const { start, end, ids } of found) {
      if ([...ids].some((id) => present?.has(id))) continue
      const skills = [...ids].filter((id) => !takenBack?.has(id))
      if (skills.length === 0) continue
      matches.push({ start, end, skills, sure: own && ids.size === 1 })
    }
    out = inOrder([...out, ...found])
  }
  return matches.sort((a, b) => a.start - b.start)
}

interface Candidate extends TextRange {
  id: string
}

function candidates(
  text: string,
  words: readonly Word[],
  { starts, unspaced }: Phrases,
): Candidate[] {
  const found: Candidate[] = []
  for (let i = 0; i < words.length; i += 1) {
    for (const phrase of starts.get(startOf(words[i].plain)) ?? []) {
      if (!saidAt(text, words, i, phrase)) continue
      const { start } = words[i]
      const { end } = words[i + phrase.words.length - 1]
      if (standsAlone(text, start, end))
        found.push({ start, end, id: phrase.id })
    }
  }
  if (unspaced.length === 0 || !UNSPACED.test(text)) return found
  const lower = text.toLowerCase()
  // A letter that changes its length: the places would not fit the text.
  if (lower.length !== text.length) return found
  for (const phrase of unspaced) {
    let start = lower.indexOf(phrase.text)
    while (start >= 0) {
      const end = start + phrase.text.length
      if (wordLimits(text, start, end))
        found.push({ start, end, id: phrase.id })
      start = lower.indexOf(phrase.text, end)
    }
  }
  return found
}

/** The phrases of a dictated piece: by their letters, however the words are
 *  parted, and only those that were heard. */
function spoken(
  text: string,
  words: readonly Word[],
  piece: Dictated,
  { starts }: Phrases,
): Candidate[] {
  const found: Candidate[] = []
  const inPiece = words.filter(
    (word) => word.start >= piece.start && word.end <= piece.end,
  )
  for (let i = 0; i < inPiece.length; i += 1) {
    const { start, plain } = inPiece[i]
    let ahead = plain
    for (let n = i + 1; ahead.length < MAX_CHARS && n < inPiece.length; n += 1)
      ahead += inPiece[n].plain
    // "a part" is said like "apart", and the other way round.
    for (const key of new Set([startOf(ahead), ahead[0]])) {
      for (const { id, joined } of starts.get(key) ?? []) {
        // An ending changes the last letter at most.
        if (!ahead.startsWith(joined.letters.slice(0, -1))) continue
        const ends = endsOf(text, inPiece, i, joined).filter((end) =>
          standsAlone(text, start, end),
        )
        if (ends.length === 0 || !isIn(piece.heard, joined)) continue
        for (const end of ends) found.push({ start, end, id })
      }
    }
  }
  return found
}

/** Whether what `found` has of a dictated piece was heard. All of it need not
 *  be of the piece: the person may have typed the rest. */
function wasHeard(text: string, found: TextRange, piece: Dictated): boolean {
  const start = Math.max(found.start, piece.start)
  const end = Math.min(found.end, piece.end)
  if (start >= end) return true
  const part = text.slice(start, end)
  if (UNSPACED.test(part)) {
    return piece.heard.withoutGaps.includes(withoutGaps(part))
  }
  const joined = joinedOf(wordsOf(part).map((word) => word.plain))
  return joined.letters === '' || isIn(piece.heard, joined)
}

/** Whether words of `heard` have these letters, however they are parted. */
function isIn({ text, words, answers }: Heard, joined: Joined): boolean {
  const asked = `${joined.letters} ${joined.last}`
  const known = answers.get(asked)
  if (known !== undefined) return known
  const isHeard = words.some(
    (_, i) => endsOf(text, words, i, joined).length > 0,
  )
  answers.set(asked, isHeard)
  return isHeard
}

/** Where words from the one at `from` on have these letters, in any form. */
function endsOf(
  text: string,
  words: readonly Word[],
  from: number,
  { letters, last }: Joined,
): number[] {
  const ends: number[] = []
  const lead = letters.length - last.length
  let joined = ''
  for (let n = from; n < words.length; n += 1) {
    const gap = n > from ? text.slice(words[n - 1].end, words[n].start) : ''
    if (!/^(?:\s*|-)$/.test(gap)) break
    joined += words[n].plain
    // An ending adds four letters at most: "babysitting".
    if (joined.length > letters.length + 4) break
    if (
      joined.slice(0, lead) === letters.slice(0, lead) &&
      isFormOf(joined.slice(lead), last)
    )
      ends.push(words[n].end)
  }
  return ends
}

/** Those that nothing in `out` covers, the longest of each place. */
function longest(
  found: Candidate[],
  out: readonly TextRange[],
): (TextRange & { ids: Set<string> })[] {
  const chosen: (TextRange & { ids: Set<string> })[] = []
  found.sort((a, b) => a.start - b.start || b.end - a.end)
  let next = 0
  for (const { start, end, id } of found) {
    while (next < out.length && out[next].end <= start) next += 1
    if (next < out.length && out[next].start < end) continue
    const last = chosen[chosen.length - 1]
    if (last && last.start === start && last.end === end) last.ids.add(id)
    else if (!last || start >= last.end) {
      chosen.push({ start, end, ids: new Set([id]) })
    }
  }
  return chosen
}

function saidAt(
  text: string,
  words: readonly Word[],
  at: number,
  phrase: Phrase,
): boolean {
  for (let n = 0; n < phrase.words.length; n += 1) {
    const word = words[at + n]
    if (!word || !isFormOf(word.plain, phrase.words[n])) return false
    if (n === 0) continue
    const gap = text.slice(words[at + n - 1].end, word.start)
    // Spaces or one line break; "follow-up" may also be "follow up".
    if (/^[^\S\n]*\n?[^\S\n]*$/.test(gap)) {
      if (gap !== '' && /^-?$/.test(phrase.gaps[n])) continue
    }
    if (phrase.gaps[n] === '' || gap.trim() !== phrase.gaps[n]) return false
  }
  return true
}

/** By start, with those that touch or overlap made one. */
function inOrder(ranges: TextRange[]): TextRange[] {
  const sorted = ranges
    .filter((range) => range.end > range.start)
    .sort((a, b) => a.start - b.start)
  const merged: TextRange[] = []
  for (const range of sorted) {
    const last = merged[merged.length - 1]
    if (last && range.start <= last.end) {
      last.end = Math.max(last.end, range.end)
    } else {
      merged.push({ ...range })
    }
  }
  return merged
}
