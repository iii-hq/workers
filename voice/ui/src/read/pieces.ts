/** A stretch of a text that is spoken in one go, and where it begins there. */
export interface Piece {
  start: number
  text: string
}

const SENTENCE_END = /[.!?…]["'”’)\]]*(?=\s)|[。！？]["'”’）」』]*|\n/gu

/**
 * `text` from `from` on, cut into clips of whole sentences, each no longer
 * than `limit` characters as the voice counts them: an emoji is one. The first
 * one is a single sentence, so that it is heard soon.
 */
export function pieces(text: string, limit: number, from = 0): Piece[] {
  if (!Number.isFinite(limit) || limit < 1) throw new Error('Invalid speech character limit.')
  const cap = Math.floor(limit)
  const out: Piece[] = []
  let start = from
  /** Where a clip from `start` ends at the latest. */
  let far = after(text, start, cap)
  const take = (end: number) => {
    const raw = text.slice(start, end)
    const said = raw.trim()
    if (said) out.push({ start: start + raw.length - raw.trimStart().length, text: said })
    start = end
    far = after(text, start, cap)
  }
  let ready = from
  const ends = [...text.matchAll(SENTENCE_END)].map((match) => match.index + match[0].length)
  for (const end of [...ends, text.length]) {
    if (end <= start) continue
    if (end > far && ready > start) take(ready)
    while (end > far) take(lastBreak(text, start, far))
    ready = end
    if (!out.length) take(end)
  }
  take(text.length)
  return out
}

/** The place `count` characters behind `start`, never inside one. */
function after(text: string, start: number, count: number): number {
  let at = start
  for (let taken = 0; taken < count && at < text.length; taken++) at += (text.codePointAt(at) ?? 0) > 0xffff ? 2 : 1
  return at
}

/** The last space between `start` and `end`, or `end` for one long word. */
function lastBreak(text: string, start: number, end: number): number {
  for (let at = end; at > start; at--) if (/\s/.test(text[at] ?? '')) return at
  return end
}
