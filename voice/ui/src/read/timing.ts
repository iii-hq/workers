/**
 * When each word of a clip is spoken. Real times come from the voice, when it
 * gives them (ElevenLabs does); else they are guessed from how long the clip
 * is. `estimateWords` and `wordIndexAt` are T3 Code's, see
 * `THIRD_PARTY_NOTICES.md`.
 */

/** A word of a clip: its place in the clip's text, and the second it begins. */
export interface TimedWord {
  start: number
  end: number
  startSeconds: number
}

/** One word as `voice::speak` answers it, in seconds from the start of the audio. */
export interface WordTime {
  text: string
  start: number
  end: number
}

/** A seek lands up to one MP3 frame before the word; that still counts as the word. */
export const WORD_START_TOLERANCE_SECONDS = 0.06

/** Spread the words of `text` over its audio by length, with longer pauses after punctuation. */
export function estimateWords(text: string, durationSeconds: number): TimedWord[] {
  const matches = [...text.matchAll(/\S+/g)]
  const weights = matches.map(
    ([word]) => word.length + 1 + (/[.!?。！？]$/u.test(word) ? 4 : /[,;:，、；：]$/u.test(word) ? 2 : 0),
  )
  const total = weights.reduce((sum, weight) => sum + weight, 0)
  let elapsed = 0
  return matches.map((match, index) => {
    const startSeconds = (elapsed / total) * durationSeconds
    elapsed += weights[index]
    return { start: match.index, end: match.index + match[0].length, startSeconds }
  })
}

function isWordTime(value: unknown): value is WordTime {
  const word = value as Partial<WordTime> | null
  return typeof word?.text === 'string' && Number.isFinite(word.start) && (word.start as number) >= 0
}

/**
 * The voice's own times, each at its word of `text`; null when they don't fit
 * it. A voice may have been given another spelling of a word than the text
 * has, so the same number of words is enough; else each is looked up in order.
 */
export function givenWords(text: string, given: unknown): TimedWord[] | null {
  if (!Array.isArray(given) || !given.length || !given.every(isWordTime)) return null
  if (given.some((word, index) => index > 0 && word.start < given[index - 1].start)) return null
  const own = [...text.matchAll(/\S+/g)]
  if (own.length === given.length) {
    return own.map((match, index) => ({
      start: match.index,
      end: match.index + match[0].length,
      startSeconds: given[index].start,
    }))
  }
  const found: TimedWord[] = []
  let from = 0
  for (const word of given) {
    const at = word.text ? text.indexOf(word.text, from) : -1
    if (at === -1) continue
    from = at + word.text.length
    found.push({ start: at, end: from, startSeconds: word.start })
  }
  return found.length * 2 > own.length ? found : null
}

/** The word spoken at `seconds`: the last one that began, or -1 before the first. */
export function wordIndexAt(words: readonly TimedWord[], seconds: number): number {
  let low = 0
  let high = words.length - 1
  let found = -1
  while (low <= high) {
    const middle = (low + high) >> 1
    if (words[middle].startSeconds <= seconds + WORD_START_TOLERANCE_SECONDS) {
      found = middle
      low = middle + 1
    } else high = middle - 1
  }
  return found
}
