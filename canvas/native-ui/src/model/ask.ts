/** Which part of what an agent wrote is its question, for the places with fewer lines than all of it needs. */

const STOPS = '.!?…。！？؟'
const ASKS = '?？؟'
/** After these nothing has to come for the sentence to be over. */
const FULL = '。！？؟'
const CLOSERS = '"\'”’»)]）」』'
/** With a stop that is a part of them. The dotted ones ("e.g.", "z.B.") are told by their shape. */
const SHORT = [
  'vs',
  'cf',
  'approx',
  'incl',
  'fig',
  'mr',
  'mrs',
  'ms',
  'dr',
  'st',
  'sr',
  'sra',
  'p.ex',
  'ex',
  'max',
  'min',
]
const DOTTED = /^[^\s.\d](\.[^\s.\d])+$/

const isDigit = (c: string) => c >= '0' && c <= '9'
const isLower = (c: string) => c.toUpperCase() !== c && c.toLowerCase() === c
const isUpper = (c: string) => c.toLowerCase() !== c

/** Where the sentence that has a stop at `at` is over, or where to look on when that stop ends nothing. */
function stopAt(text: string, at: number): { next: number; over: boolean; asks: boolean } {
  let end = at
  while (end < text.length && STOPS.includes(text[end])) end++
  const run = text.slice(at, end)
  let next = end
  while (next < text.length && CLOSERS.includes(text[next])) next++
  const asks = [...run].some((c) => ASKS.includes(c))
  const is = (over: boolean) => ({ next, over, asks })
  const gap = /^\s*/.exec(text.slice(next, next + 40))?.[0] ?? ''
  const then = text[next + gap.length]
  if (then === undefined || gap.includes('\n')) return is(true)
  if ([...run].some((c) => FULL.includes(c)) && next === end) return is(true)
  // It goes on after what was quoted, or in brackets: `Say "Why?", or nothing`.
  if (',;:'.includes(then) || (next > end && (isLower(then) || STOPS.includes(then)))) return is(false)
  if (asks || run.includes('!')) return is(!!gap || !(isLower(then) || isDigit(then) || '=&/'.includes(then)))
  if (run !== '.') return is(!isLower(then))
  const word = (/[^\s("'“‘«[]*$/.exec(text.slice(Math.max(0, at - 24), at))?.[0] ?? '').toLowerCase()
  const isShort = DOTTED.test(word) || SHORT.includes(word) || (word === 'no' && isDigit(then))
  if (isShort) return is(isUpper(then) && (word === 'a.m' || word === 'p.m'))
  if (gap) return is(true)
  // Nothing between two sentences: `each row.Keep them`. Not `1.50`, `cart.html`, `Node.JS`.
  const before = text[at - 1] ?? ''
  const after = text[next + 1] ?? ' '
  return is(isUpper(then) && !isUpper(after) && !isUpper(before))
}

interface Sentence {
  from: number
  to: number
  asks: boolean
}

function sentencesOf(text: string): Sentence[] {
  const all: Sentence[] = []
  let from = 0
  const put = (to: number, asks: boolean) => {
    if (text.slice(from, to).trim()) all.push({ from, to, asks })
    from = to
  }
  for (let i = 0; i < text.length; ) {
    if (text[i] === '\n') {
      put(++i, false)
    } else if (STOPS.includes(text[i])) {
      const { next, over, asks } = stopAt(text, i)
      i = next
      if (over) put(i, asks)
    } else i++
  }
  put(text.length, false)
  return all
}

/** What goes on from the sentence before it: "And should it be required?" */
const GOES_ON = /^[\s"'“‘«([¿-]*(and|or|but|e|ou|mas)[\s,]/i
/** With fewer words than this it is about something that was said before it: "Keep it?" */
const SAYS_IT_ALL = 5
const leans = (sentence: string): boolean => GOES_ON.test(sentence) || sentence.trim().split(/\s+/).length < SAYS_IT_ALL

/**
 * All of `words` when it has room; else the last question in it, with those right before it for as long as they have
 * room too. One that says nothing without the sentence before it has that one with it when both have room by `holds`,
 * which may be less strict: rather its end is missing with large letters than what it is about with any. One that asks
 * nothing stays as it is.
 */
export function askOf(words: string, fits: (words: string) => boolean, holds = fits): string {
  if (fits(words)) return words
  const all = sentencesOf(words)
  const last = all.map((one) => one.asks).lastIndexOf(true)
  if (last < 0) return words
  const from = (i: number) =>
    words
      .slice(all[i].from, all[last].to)
      .trim()
      .replace(/^[-*•–—]\s+/, '')
      .replace(/\s*\n\s*/g, ' ')
  let first = last
  while (first > 0 && all[first - 1].asks && fits(from(first - 1))) first--
  while (first > 0 && leans(words.slice(all[first].from, all[first].to)) && holds(from(first - 1))) first--
  return from(first)
}
