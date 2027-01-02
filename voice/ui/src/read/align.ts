/**
 * Which word on the page a spoken word is. What is said and what is shown
 * differ: a link is said by its name, a block of code not at all. So the words
 * of both are matched in order, by letters and digits only. The matching is
 * T3 Code's (`packages/shared/src/readAloud.ts`), see `THIRD_PARTY_NOTICES.md`.
 */

export interface TextRange {
  start: number
  end: number
}

interface ComparedWord extends TextRange {
  key: string
}

/** Words end at a space, and after a Chinese, Japanese or Arabic sentence end, which no space may follow. */
const WORD = /[^\s。！？؟]*[。！？؟]+["'”’)\]）」』]?[”’)\]）」』]*|[^\s。！？؟]+/gu

/** How far ahead a word may be found before the match starts again on a run of words. */
const ALIGN_WINDOW = 8
const RESYNC_RUN = 3

/** The word of `text` at `offset`, or the next one behind a space. */
export function wordAt(text: string, offset: number): TextRange {
  for (const match of text.matchAll(WORD)) {
    const end = match.index + match[0].length
    if (end > offset) return { start: match.index, end }
  }
  return { start: text.length, end: text.length }
}

function comparedWords(text: string): ComparedWord[] {
  const words: ComparedWord[] = []
  for (const match of text.matchAll(WORD)) {
    const key = match[0].toLowerCase().replace(/[^\p{L}\p{N}]/gu, '')
    if (key) words.push({ key, start: match.index, end: match.index + match[0].length })
  }
  return words
}

/**
 * The shown word each spoken one appears as, or -1. Matches move forward; a
 * skip needs the next words to agree, and a lost match goes on at the next run
 * of equal words anywhere ahead.
 */
function alignWords(spoken: readonly ComparedWord[], shown: readonly ComparedWord[]): number[] {
  const anchors = Array.from(spoken, () => -1)
  const agrees = (from: number, to: number, length: number) => {
    for (let offset = 0; offset < length; offset++) {
      const a = spoken[from + offset]
      const b = shown[to + offset]
      if (!a || !b) return offset > 0
      if (a.key !== b.key) return false
    }
    return true
  }
  // Runs of the shown words by their text, made on the first lost match only.
  let runs: Map<string, number[]> | null = null
  const runKey = (words: readonly ComparedWord[], from: number) =>
    words.slice(from, from + RESYNC_RUN).map((word) => word.key).join(' ')
  const resync = (from: number, after: number): number => {
    if (from + RESYNC_RUN <= spoken.length) {
      if (!runs) {
        runs = new Map()
        for (let at = 0; at + RESYNC_RUN <= shown.length; at++) {
          const key = runKey(shown, at)
          const places = runs.get(key)
          if (places) places.push(at)
          else runs.set(key, [at])
        }
      }
      const at = runs.get(runKey(spoken, from))?.find((place) => place > after)
      if (at !== undefined) return at
    }
    // The last words of either side are shorter than a run.
    for (let at = Math.max(after + 1, shown.length - RESYNC_RUN + 1); at < shown.length; at++) {
      if (agrees(from, at, RESYNC_RUN)) return at
    }
    return -1
  }
  let i = 0
  let j = 0
  // A lone equal word is trusted only right after a match, and where both begin; elsewhere "the"
  // would match anywhere.
  let synced = true
  while (i < spoken.length && j < shown.length) {
    let next: { i: number; j: number } | null = null
    for (let distance = 0; distance <= ALIGN_WINDOW && !next; distance++) {
      for (let skip = 0; skip <= distance && !next; skip++) {
        if (agrees(i + skip, j + distance - skip, distance === 0 && synced ? 1 : 2)) {
          next = { i: i + skip, j: j + distance - skip }
        }
      }
    }
    if (!next) {
      const at = resync(i, j)
      if (at !== -1) next = { i, j: at }
    }
    synced = next !== null
    if (!next) {
      i++
      continue
    }
    anchors[next.i] = next.j
    i = next.i + 1
    j = next.j + 1
  }
  return anchors
}

/** The words of a spoken text, matched to the words of the text on the page. */
export class Alignment {
  private readonly spoken: ComparedWord[]
  private readonly shownWords: ComparedWord[]
  private readonly anchors: number[]

  constructor(readonly text: string, readonly shown: string) {
    this.spoken = comparedWords(text)
    this.shownWords = comparedWords(shown)
    this.anchors = alignWords(this.spoken, this.shownWords)
  }

  private match(index: number): ComparedWord | undefined {
    return this.shownWords[this.anchors[index] ?? -1]
  }

  /**
   * Where the spoken text from `start` to `end` stands on the page. Something
   * said in other words than it is shown with, such as a link by its name, is
   * what stands between the matched words around it, on one line.
   */
  shownAt(start: number, end: number): TextRange | null {
    const first = this.spoken.findIndex((word) => word.end > start && word.start < end)
    if (first === -1) return null
    let last = first
    const range = { start: Number.POSITIVE_INFINITY, end: Number.NEGATIVE_INFINITY }
    for (let index = first; index < this.spoken.length && this.spoken[index].start < end; index++) {
      last = index
      const match = this.match(index)
      if (!match) continue
      range.start = Math.min(range.start, match.start)
      range.end = Math.max(range.end, match.end)
    }
    if (range.start < range.end) return range
    let before = 0
    for (let index = first - 1; index >= 0 && !before; index--) before = this.match(index)?.end ?? 0
    let after = this.shown.length
    for (let index = last + 1; index < this.spoken.length; index++) {
      const match = this.match(index)
      if (match) {
        after = match.start
        break
      }
    }
    const between = this.shown.slice(before, after)
    const text = between.trim()
    if (!text || text.includes('\n')) return null
    const at = before + between.length - between.trimStart().length
    return { start: at, end: at + text.length }
  }

  /**
   * Where the spoken word begins that the page shows at `offset`, or the next
   * one behind it; null when there is none. What is shown in other words than it
   * is said with is found as `shownAt` lights it.
   */
  spokenAt(offset: number): number | null {
    const shown = this.shownWords.findIndex((word) => word.end > offset)
    if (shown === -1) return null
    let before = -1
    let next = this.spoken.length
    for (const [index, anchor] of this.anchors.entries()) {
      if (anchor === -1) continue
      if (anchor >= shown) {
        next = index
        break
      }
      before = index
    }
    const direct = this.match(next)
    if (this.anchors[next] !== shown && next - before > 1) {
      const between = this.shown.slice(this.match(before)?.end ?? 0, direct?.start ?? this.shown.length)
      if (!between.trim().includes('\n')) return this.spoken[before + 1].start
    }
    return direct ? this.spoken[next].start : null
  }
}
