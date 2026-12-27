/**
 * What is worth a look: at most a handful of questions, each about one
 * memory or two, that a person answers in a tap. They are guesses made from
 * the words, so each says why it asks, and one that was answered with "both"
 * is not asked again.
 */

import type { Memory } from './api'
import { descending } from './order'
import type { Place } from './places'
import { DAY } from './time'
import { dayTime, endDay, keywords, type Moment, spoken, times } from './words'

export type Ask = 'two' | 'twice' | 'ending' | 'note' | 'old'

export interface Question {
  /** What it is about, for good: what `kept` remembers. */
  id: string
  kind: Ask
  /** One, or the two to choose from. */
  keys: readonly string[]
  title: string
  why: string
  yes: string
  no: string
  /** What the answer does. */
  after: string
}

/** The questions about one memory that picking it over another answers too. */
export const settledBy = (key: string): string[] => [`note ${key}`, `old ${key}`]

/** Nights a memory can go without a word before it is worth asking. */
const QUIET = 21
/** How near its end one that runs out is asked about. */
const NEAR = 2.5 * DAY

/** A word without its plural, so that "Fridays" is "Friday". */
const stem = (word: string): string => word.replace(/ies$/, 'y').replace(/([^s])s$/, '$1')
/** A word as a number: FNV-1a. */
const numbered = (word: string): number => {
  let n = 0x811c9dc5
  for (let i = 0; i < word.length; i++) n = Math.imul(n ^ word.charCodeAt(i), 0x01000193)
  return n >>> 0
}
/**
 * Words to compare, each once: numbers in order, four bytes each. A set of the
 * words themselves is a piece of the heap for each: 53 MB for 5,000 memories of
 * 1,000 letters, of the 64 there are.
 */
const packed = (words: readonly string[]): Uint32Array => Uint32Array.from(new Set(words.map(numbered))).sort()

interface Words {
  stems: Uint32Array
  numbers: Uint32Array
}
/** The words of a text, taken apart once: a search over thousands of memories reads each many times. */
let taken = new Map<string, Words>()
/** Turns since the last stop: what a search costs. */
let spent = 0
const wordsOf = (text: string): Words => {
  let words = taken.get(text)
  if (!words) {
    spent += text.length * LETTER
    words = { stems: packed(spoken(keywords(text)).map(stem)), numbers: packed(text.match(/\d+/g) ?? []) }
    taken.set(text, words)
  }
  return words
}

const common = (a: Uint32Array, b: Uint32Array): number => {
  let n = 0
  for (let i = 0, j = 0; i < a.length && j < b.length; ) {
    if (a[i] === b[j]) n++
    if (a[i] <= b[j]) i++
    else j++
  }
  return n
}

/** Whether two memories of one place say the same thing: with other numbers, or in other words. */
export function pair(a: Memory, b: Memory): 'two' | 'twice' | null {
  if (a.bank !== b.bank || a.pinned || b.pinned || !a.about.some((x) => b.about.includes(x))) return null
  const [x, y] = [wordsOf(a.text), wordsOf(b.text)]
  spent += 3 * (x.stems.length + y.stems.length)
  const both = common(x.stems, y.stems)
  const least = Math.min(x.stems.length, y.stems.length)
  if (x.numbers.length && y.numbers.length && !common(x.numbers, y.numbers)) {
    return both >= 2 && both * 2 >= least ? 'two' : null
  }
  return both >= 3 && both * 5 >= least * 3 ? 'twice' : null
}

export interface Pair {
  kind: 'two' | 'twice'
  /** The one said last, which is the answer it proposes. */
  a: string
  b: string
}

/** How far back it looks for one said again: the last said, and the ones of its subject said before it. */
const RECENT = 400
const BEFORE = 40
/** Enough of each kind: a few are asked at once, and some are of a memory another question is about. */
const ENOUGH = 12
/** Turns of a loop in one go: some milliseconds, as a page must answer meanwhile. What a letter is worth, and a pair with no word. */
const STEP = 50_000
const LETTER = 5
const PAIR = 60

/**
 * The memories that repeat or contradict another, of the ones `recent` gives,
 * the last said first. It stops every `STEP`: a bank can hold thousands, and
 * each one 2,000 letters.
 */
export function* seek(recent: () => readonly Memory[], kept: ReadonlySet<string>): Generator<undefined, Pair[]> {
  spent = 0
  const last = recent()
  yield
  const groups = new Map<string, Memory[]>()
  for (const m of last) {
    for (const about of m.about) {
      const key = `${m.bank}/${about}`
      const group = groups.get(key)
      if (group) group.push(m)
      else groups.set(key, [m])
    }
  }
  if (taken.size > 2 * last.length + 1000) taken = new Map()
  const out: Pair[] = []
  const counts = { two: 0, twice: 0 }
  const place = new Map(last.map((m, i) => [m.key, i]))
  yield
  for (const a of last.slice(0, RECENT)) {
    const seen = new Set<string>()
    for (const about of a.about) {
      const group = groups.get(`${a.bank}/${about}`) ?? []
      let before = 0
      for (const b of group) {
        if ((place.get(b.key) ?? 0) <= (place.get(a.key) ?? 0) || seen.has(b.key)) continue
        if (++before > BEFORE) break
        seen.add(b.key)
        const kind = pair(a, b)
        if (kind && !kept.has(idOf(kind, [a.key, b.key]))) {
          counts[kind]++
          if (counts[kind] <= ENOUGH) out.push({ kind, a: a.key, b: b.key })
        }
        spent += PAIR
        if (spent > STEP) {
          spent = 0
          yield
        }
      }
    }
    if (counts.two >= ENOUGH && counts.twice >= ENOUGH) break
  }
  return out
}

const idOf = (kind: Ask, keys: readonly string[]): string => `${kind} ${[...keys].sort().join(' ')}`

/** How many of each kind are asked at once. */
const EACH: Record<Ask, number> = { two: 2, twice: 2, ending: 2, note: 1, old: 1 }

export function questions(
  known: {
    all: readonly Memory[]
    memory: (key: string) => Memory | null
    places: readonly Place[]
  },
  pairs: readonly Pair[],
  at: Moment,
  kept: ReadonlySet<string> = new Set(),
): Question[] {
  const told = (m: Memory | null): m is Memory =>
    m !== null && m.gone === null && (m.until === null || m.until > at.now)
  /** The ones that a question about one memory can be about: there can be thousands, and they are gone through once. */
  const [ending, notes, quiet]: [Memory[], Memory[], Memory[]] = [[], [], []]
  const repositories = new Set(known.places.flatMap((p) => (p.kind === 'repository' ? [p.bank] : [])))
  const long = at.now - QUIET * DAY
  for (const m of known.all) {
    if (m.until !== null) {
      if (told(m) && m.until - at.now < NEAR) ending.push(m)
    } else if (m.said === 1 && m.last < long && !m.note && !m.pinned && repositories.has(m.bank)) quiet.push(m)
    if (m.note && told(m)) notes.push(m)
  }
  const out: Question[] = []
  const used = new Set<string>()
  const counts: Record<Ask, number> = { two: 0, twice: 0, ending: 0, note: 0, old: 0 }
  const add = (kind: Ask, ms: readonly Memory[], more: Omit<Question, 'id' | 'kind' | 'keys'>, id = '') => {
    const keys = ms.map((m) => m.key)
    const q = { id: `${idOf(kind, keys)}${id}`, kind, keys, ...more }
    if (kept.has(q.id) || keys.some((key) => used.has(key))) return
    counts[kind]++
    for (const m of ms) used.add(m.key)
    out.push(q)
  }

  const full = (kind: Ask): boolean => counts[kind] >= EACH[kind]
  const both = (kind: Pair['kind']) =>
    pairs.flatMap((p) => {
      if (p.kind !== kind) return []
      const [a, b] = [known.memory(p.a), known.memory(p.b)]
      return told(a) && told(b) ? [[a, b] as const] : []
    })
  for (const [a, b] of both('two')) {
    if (full('two')) break
    add('two', [a, b], {
      title: `Two answers about ${a.about.find((x) => b.about.includes(x)) ?? ''}`,
      why: 'Same subject, other numbers. Which one should a chat be told?',
      yes: 'Keep this one',
      no: 'Both are true',
      after: 'The other one leaves, and points to the one you keep.',
    })
  }
  for (const [a, b] of both('twice')) {
    if (full('twice')) break
    // The one said more is the one to keep.
    const [first, second] = b.said > a.said ? [b, a] : [a, b]
    add('twice', [first, second], {
      title: 'Said twice, in other words',
      why: 'They seem to say the same. One is enough, and it keeps the count of both.',
      yes: 'Make it one',
      no: 'Keep both',
      after: 'The one you keep absorbs the other.',
    })
  }
  for (const m of descending(ending, (m) => -(m.until ?? 0))) {
    if (full('ending')) break
    const when = endDay(m.until ?? 0, at)
    add(
      'ending',
      [m],
      {
        title: when === 'today' || when === 'tomorrow' ? `Gone ${when}` : `Gone on ${FULL[when] ?? when}`,
        why: m.tags.includes('transient')
          ? 'It was said for a week, so chats are told it for 7 days after you last said it.'
          : 'It names a ticket, a pull request or a commit, so chats are told it for 7 days after you last said it.',
        yes: 'Still true',
        no: 'Let it go',
        after: 'Still true gives it 7 more days, from today.',
      },
      // Said again, it ends another day, and that is another question.
      ` ${m.last}`,
    )
  }
  for (const m of descending(notes, (m) => m.first)) {
    if (full('note')) break
    add('note', [m], {
      title: 'Nobody told it this',
      why: m.title
        ? `An agent wrote it down while it worked on “${m.title}”.`
        : 'An agent wrote it down while it worked.',
      yes: 'That’s right',
      no: 'Forget it',
      after: 'Chats are told it already. Right makes it yours: it counts as said by you.',
    })
  }
  for (const m of descending(quiet, (m) => -m.last)) {
    if (full('old')) break
    add('old', [m], {
      title: `Said once, ${Math.floor((at.now - m.last) / DAY)} days ago`,
      why: 'It never came up again in anything you said.',
      yes: 'Still true',
      no: 'Forget it',
      after: 'Left alone, it stays, and chats are told it when it comes up.',
    })
  }
  return out
}

const FULL: Record<string, string> = {
  Mon: 'Monday',
  Tue: 'Tuesday',
  Wed: 'Wednesday',
  Thu: 'Thursday',
  Fri: 'Friday',
  Sat: 'Saturday',
  Sun: 'Sunday',
}

/** Under a memory in a question: who said it, when, and where it is told. */
export function lineOf(m: Memory, place: Place, at: Moment): string {
  const who = m.note ? 'An agent’s note' : times(m.said)
  return `${who}, ${m.said > 1 ? 'last ' : ''}${dayTime(at, m.last)} · ${place.name}`
}
