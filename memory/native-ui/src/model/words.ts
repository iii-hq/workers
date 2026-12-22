/** What the screens say of a memory. Every date is on the person's clock. */

import type { Line, Memory, Source } from './api'
import { WEEK_TAG } from './api'
import { holds } from './match'
import { type Clock, clockTime, DAY, dateText, daysAway, parts, WEEKDAYS } from './time'

/** A clock and the present on it. */
export interface Moment {
  clock: Clock
  now: number
}

export const times = (n: number): string => (n === 1 ? 'Said once' : n === 2 ? 'Said twice' : `Said ${n} times`)

const JUST = 60_000

/** `today`, `yesterday`, `Wed`, `9 Dec`, `9 Dec 2025`. */
export function day({ clock, now }: Moment, at: number): string {
  const away = daysAway(clock, at, now)
  if (away >= 0) return 'today'
  if (away === -1) return 'yesterday'
  if (away > -7) return WEEKDAYS[parts(clock, at).weekday]
  return dateText(clock, at, now)
}

/** `just now`, `today 11:52`, else the day. */
export function dayTime(m: Moment, at: number): string {
  if (m.now - at < JUST) return 'just now'
  return daysAway(m.clock, at, m.now) >= 0 ? `today ${clockTime(m.clock, at)}` : day(m, at)
}

export const capital = (text: string): string => text.charAt(0).toUpperCase() + text.slice(1)

/** Who it comes from and when: `Said 3 times, last today`, `An agent’s note, yesterday`. */
export function heard(m: Memory, at: Moment, full = false): string {
  const when = full || at.now - m.last < JUST ? dayTime(at, m.last) : day(at, m.last)
  if (m.note) return `An agent’s note, ${when}`
  return `${times(m.said)}, ${m.said > 1 ? 'last ' : ''}${when}`
}

/** How long chats are still told it: `until Fri`, `until 25 Dec`, `not told any more`; null: until a person says otherwise. */
export function ends(until: number | null, at: Moment): string | null {
  if (until === null) return null
  if (until <= at.now) return 'not told any more'
  return `until ${endDay(until, at)}`
}

export function endDay(until: number, at: Moment): string {
  const away = daysAway(at.clock, until, at.now)
  if (away === 0) return 'today'
  if (away === 1) return 'tomorrow'
  return away < 7 ? WEEKDAYS[parts(at.clock, until).weekday] : dateText(at.clock, until, at.now)
}

/** How far the end is: `today`, `tomorrow`, `in 3 days`. */
export function left(until: number, at: Moment): string {
  if (until <= at.now) return 'not told'
  const away = daysAway(at.clock, until, at.now)
  return away === 0 ? 'today' : away === 1 ? 'tomorrow' : `in ${away} days`
}

/** What the memory is about, first of all. */
export const subject = (m: Memory): string | null => m.about[0] ?? null

/** What its page is called: `Reviews`; a name with a sign in it stays as it is written (`warehouse-api`). */
export function titleOf(m: Memory): string {
  const about = subject(m)
  if (!about) return 'One memory'
  return /^[\p{L} ]+$/u.test(about) ? capital(about) : about
}

// ── What ends with its work item (the worker's types.rs › names_work_item) ──

const STANDARDS = new Set(
  `ADR AES BR COVID CRC CVE CWE ECMA EIP ERC ES FIPS GHSA GLM GMT GPT HTTP IE IEEE IPV ISO MD PEP PG RFC RSA
  RUSTSEC SHA SQL SSL TLS UTC UTF WCAG`.split(/\s+/),
)
const PULL_REQUEST = /\b(?:pr|pull request)\s*#?\d+\b|#\d{2,5}\b/i

/** Whether a text names a ticket, a pull request or a commit: chats are told it for a week after it was last said. */
export function namesWork(text: string): boolean {
  if (PULL_REQUEST.test(text)) return true
  for (const [, key] of text.matchAll(/\b([A-Z]{2,10})-\d+\b/g)) if (!STANDARDS.has(key)) return true
  for (const found of text.matchAll(/\b[0-9a-f]{7,40}\b/g)) {
    const [hash] = found
    const [before, after] = [text[found.index - 1], text[found.index + hash.length]]
    if (before !== '#' && before !== '-' && after !== '-' && /\d/.test(hash) && /[a-f]/.test(hash)) return true
  }
  return false
}

export const WEEK = 7 * DAY

/** When chats stop being told it, as the worker works it out; a closed ticket only the worker knows of. */
export const untilOf = (m: Memory): number | null =>
  !m.pinned && (m.tags.includes(WEEK_TAG) || namesWork(m.text)) ? m.last + WEEK : null

// ── The words that bring a memory up (the worker's store.rs › STOPWORDS) ──

const STOPWORDS = new Set(
  `a about again all also am an and any are as at be been being but by can could d did do does doing for from had has
  have having he her here hers him his how i if in into is it its just ll m me mine more most my myself no not now of
  off on only or other our out over own re s same she should so some still such t than that the their them then there
  these they this those to too under up ve very was we were what when where which who whom whose why will with would
  you your yours`.split(/\s+/),
)

/** The words of a text that count, in order, each once. Numbers count too, and say nothing alone. */
export const keywords = (text: string): string[] => [
  ...new Set((text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? []).filter((w) => !STOPWORDS.has(w))),
]

export const spoken = (words: readonly string[]): string[] => words.filter((w) => /\p{L}/u.test(w))

/**
 * Letters read before the search below gives way, each once for every word
 * looked for, and what looking at one costs in them: some milliseconds.
 */
const STEP = 300_000
const LOOK = 60

/** The worker keeps one memory of the same words, whatever their case and the space between them. */
export const sameWords = (a: string, b: string): boolean => plain(a) === plain(b)
const plain = (text: string): string => text.trim().split(/\s+/).join(' ').toLowerCase()

/**
 * Of what is known, the memory closest to `text`: the one of the same words in `bank`, or two words of it at least.
 * It stops now and then, as there can be thousands.
 */
export function* closest(text: string, known: readonly Memory[], bank = ''): Generator<undefined, Memory | null> {
  const words = spoken(keywords(text)).slice(0, TELLING)
  const same = plain(text)
  const [begins] = same.split(' ')
  let best: { m: Memory; n: number } | null = null
  let spent = 0
  for (const m of known) {
    spent += (LOOK + m.text.length) * words.length
    if (spent > STEP) {
      yield
      spent = 0
    }
    const low = m.text.toLowerCase()
    if (m.bank === bank && low.startsWith(begins) && plain(low) === same) return m
    const n = words.filter((w) => holds(low, w)).length
    if (n < 2) continue
    if (!best || n > best.n || (n === best.n && m.said > best.m.said)) best = { m, n }
  }
  return best?.m ?? null
}

/** The worker keeps a memory of 3 to 2,000 bytes of UTF-8. */
const LEAST = 3
const MOST = 2000
export const TOO_LONG = 'That is a page. Say it in a sentence or two.'

export const tooShort = (text: string): boolean => text.trim().length < LEAST
export function tooLong(text: string): boolean {
  let bytes = 0
  for (const letter of text.trim()) {
    const code = letter.codePointAt(0) ?? 0
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4
    if (bytes > MOST) return true
  }
  return false
}

/** Words of a text looked for in others; and how much of a conversation is read for them, the last of it first. */
const TELLING = 40
const HEARD = 60_000

/** The sentence of the person a memory came from: the line that shares most with it, the last of them. */
export function quote(source: Source, text: string): string | null {
  const words = keywords(text).slice(0, TELLING)
  const said = source.lines.filter((line) => line.role === 'user')
  let room = HEARD
  let from = said.length
  while (from > 0 && room > 0) room -= said[--from].text.length
  let best: { line: Line; n: number } | null = null
  for (const line of said.slice(from)) {
    // Not taken apart: a line can be 12,000 characters, and a conversation many of them.
    const low = line.text.toLowerCase()
    const n = words.filter((w) => holds(low, w)).length
    if (n >= (best?.n ?? 1)) best = { line, n }
  }
  // With no word in common, only the one thing they said can be where it came from.
  return (best?.line ?? (said.length === 1 ? said[0] : null))?.text ?? null
}

/** What the person said to it, short enough to read in a row. */
export const clipped = (text: string, most = 280): string =>
  text.length <= most ? text : `${text.slice(0, most).replace(/\s+\S*$/, '')}…`
