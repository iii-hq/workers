/**
 * What is worth a look: at most a handful of questions, each about one
 * memory or two, that a person answers in a tap. They are guesses made from
 * the words, so each says why it asks, and one that was answered with "both"
 * is not asked again.
 */

import type { Memory } from './api'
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
const stems = (text: string): Set<string> => new Set(spoken(keywords(text)).map(stem))
const numbers = (text: string): Set<string> => new Set(text.match(/\d+/g) ?? [])

/** Whether two memories of one place say the same thing: with other numbers, or in other words. */
export function pair(a: Memory, b: Memory): 'two' | 'twice' | null {
  if (a.bank !== b.bank || a.pinned || b.pinned || !a.about.some((x) => b.about.includes(x))) return null
  const [x, y] = [stems(a.text), stems(b.text)]
  const both = [...x].filter((w) => y.has(w)).length
  const least = Math.min(x.size, y.size)
  const [m, n] = [numbers(a.text), numbers(b.text)]
  if (m.size && n.size && ![...m].some((d) => n.has(d))) return both >= 2 && both * 2 >= least ? 'two' : null
  return both >= 3 && both * 5 >= least * 3 ? 'twice' : null
}

/** Memories compared with each other of one subject: more is a topic, not a repetition. */
const MOST = 60

function pairs(memories: readonly Memory[]): { kind: 'two' | 'twice'; a: Memory; b: Memory }[] {
  const by = new Map<string, Memory[]>()
  for (const m of memories) {
    for (const about of m.about) {
      const key = `${m.bank}/${about}`
      by.set(key, [...(by.get(key) ?? []), m])
    }
  }
  const seen = new Set<string>()
  const out: { kind: 'two' | 'twice'; a: Memory; b: Memory }[] = []
  for (const group of by.values()) {
    if (group.length > MOST) continue
    // What was said last is the answer it proposes.
    group.sort((a, b) => b.last - a.last)
    for (let i = 0; i < group.length; i++) {
      for (let j = i + 1; j < group.length; j++) {
        const [a, b] = [group[i], group[j]]
        const id = `${a.key} ${b.key}`
        if (seen.has(id)) continue
        seen.add(id)
        const kind = pair(a, b)
        if (kind) out.push({ kind, a, b })
      }
    }
  }
  return out.sort((x, y) => y.a.last - x.a.last)
}

/** How many of each kind are asked at once. */
const EACH: Record<Ask, number> = { two: 2, twice: 2, ending: 2, note: 1, old: 1 }

export function questions(
  memories: readonly Memory[],
  place: (bank: string) => Place,
  at: Moment,
  kept: ReadonlySet<string> = new Set(),
): Question[] {
  const told = memories.filter((m) => m.gone === null && (m.until === null || m.until > at.now))
  const out: Question[] = []
  const used = new Set<string>()
  const counts: Record<Ask, number> = { two: 0, twice: 0, ending: 0, note: 0, old: 0 }
  const add = (kind: Ask, ms: readonly Memory[], more: Omit<Question, 'id' | 'kind' | 'keys'>, id = '') => {
    const q = {
      id: `${kind} ${ms
        .map((m) => m.key)
        .sort()
        .join(' ')}${id}`,
      kind,
      keys: ms.map((m) => m.key),
      ...more,
    }
    if (counts[kind] >= EACH[kind] || kept.has(q.id) || ms.some((m) => used.has(m.key))) return
    counts[kind]++
    for (const m of ms) used.add(m.key)
    out.push(q)
  }

  for (const { kind, a, b } of pairs(told)) {
    const about = a.about.find((x) => b.about.includes(x)) ?? ''
    if (kind === 'two') {
      add('two', [a, b], {
        title: `Two answers about ${about}`,
        why: 'Same subject, other numbers. Which one should a chat be told?',
        yes: 'Keep this one',
        no: 'Both are true',
        after: 'The other one leaves, and points to the one you keep.',
      })
    }
  }
  for (const { kind, a, b } of pairs(told)) {
    if (kind !== 'twice') continue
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
  const ending = told
    .filter((m) => m.until !== null && m.until - at.now < NEAR)
    .sort((a, b) => (a.until ?? 0) - (b.until ?? 0))
  for (const m of ending) {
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
  for (const m of told.filter((m) => m.note).sort((a, b) => b.first - a.first)) {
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
  const quiet = told.filter(
    (m) =>
      m.said === 1 &&
      !m.agent &&
      !m.pinned &&
      m.until === null &&
      place(m.bank).kind === 'repository' &&
      at.now - m.last > QUIET * DAY,
  )
  for (const m of quiet.sort((a, b) => a.last - b.last)) {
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
