/**
 * The search as both pages have it. What is looked for is one line of text, and its filters are words in it, such as
 * `from:@bia`: a chip is only another way to write one. The worker says which it understood and where they stand.
 */

import type { Conversation, Filter, Person } from './api'

/** Accents and case do not matter. */
export const bare = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

export const CHIPS = ['from', 'in', 'date', 'has'] as const
export type Chip = (typeof CHIPS)[number]

export const CHIP_NAMES: Record<Chip, string> = { from: 'From', in: 'In', date: 'Date', has: 'Has' }

const DATES = ['before', 'after', 'on']

export const isOf = (chip: Chip, f: Filter) => (chip === 'date' ? DATES.includes(f.is) : f.is === chip)

const capital = (words: string) => words.charAt(0).toUpperCase() + words.slice(1)

/** What a chip says: "From: Bia", "After: 1 December", "Saved". */
export const chipLabel = (f: Filter) => (f.is === 'is' ? capital(f.label) : `${capital(f.is)}: ${f.label}`)

/** The filters of an answer that are still in the text, which may have gone on since it was asked. */
export function standing(query: string, filters: readonly Filter[]): Filter[] {
  let from = 0
  return filters.flatMap((f) => {
    let start = query.startsWith(f.text, f.start) ? f.start : query.indexOf(f.text, from)
    const alone = (at: number) => /^\s?$/.test(query.charAt(at - 1)) && /^\s?$/.test(query.charAt(at + f.text.length))
    while (start >= 0 && !alone(start)) start = query.indexOf(f.text, start + 1)
    if (start < 0) return []
    from = start + f.text.length
    return [{ ...f, start, end: from }]
  })
}

/** The text without these filters. */
export function without(query: string, filters: readonly Filter[]): string {
  let text = query
  for (const f of [...filters].sort((a, b) => b.start - a.start)) {
    text = `${text.slice(0, f.start).trimEnd()} ${text.slice(f.end).trimStart()}`
  }
  return text.trim()
}

/** The text with a filter in it, in the place of another one or at its end, ready for the next word. */
export function put(query: string, filter: string, instead?: Filter): string {
  if (instead) return query.slice(0, instead.start) + filter + query.slice(instead.end)
  return `${query.trimEnd()} ${filter} `.trimStart()
}

/** The whole text: the filters that are chips, and what is in the field. */
export const joined = (set: string, typed: string): string => (set ? `${set} ${typed}` : typed)

const ONE = /([a-z]+):(["“”„][^"“”„]*["“”„]?|\S+)/gi

/** The chips that are set. One that the worker did not tell of yet shows what is written in it. */
export function chipsOf(set: string, known: readonly Filter[]): Filter[] {
  return [...set.matchAll(ONE)].map((found) => {
    const [text, is, value] = found
    const label = value.replace(/["“”„]/g, '')
    const said = known.find((f) => f.text === text)
    const start = found.index
    return {
      ...(said ?? { is: is.toLowerCase() as Filter['is'], text, label, says: '', problem: null }),
      start,
      end: start + text.length,
    }
  })
}

/** Without the chip that was set last. */
export const withoutLast = (set: string): string => without(set, chipsOf(set, []).slice(-1))

const writtenIn = (f: Filter) => f.text.slice(f.text.indexOf(':') + 1)
const isQuoted = (value: string) => /^["“”„].+["“”„]$/.test(value)

/**
 * `from:Bia` and what stands after it is the beginning of "Bia Ramos", or all of it and the worker did not say so yet.
 * One with an @ is chosen, or typed in full.
 */
export function mayGoOn(f: Filter, after: string, people: readonly Person[]): boolean {
  const value = writtenIn(f)
  if ((f.is !== 'from' && f.is !== 'in') || /^["“”„@#]/.test(value)) return false
  const written = bare(value + after.replace(/\s+/g, ' '))
  return people.some((p) => {
    const name = bare(p.display_name)
    return name.startsWith(`${bare(value)} `) && (name.startsWith(written) || written.startsWith(`${name} `))
  })
}

/** As it stands among the chips, where a space ends it. */
export const asChip = (f: Filter): string => {
  const value = writtenIn(f)
  return /\s/.test(value) && !isQuoted(value) ? `${f.is}:"${value}"` : f.text
}

/** Whether a filter is typed to its end: with more letters it would be another one that there is. */
function isWhole(f: Filter, people: readonly Person[], conversations: readonly Conversation[]): boolean {
  const value = bare(writtenIn(f))
  if (DATES.includes(f.is)) return /^(today|yesterday|\d+d|\d{4}-\d{2}-\d{2})$/.test(value)
  if (f.is === 'has' || f.is === 'is' || isQuoted(value)) return true
  const names = people.map((p) => p.name)
  const titles = conversations.filter((c) => c.kind !== 'direct').map((c) => c.title)
  const all = { '@': names, '#': titles }[value.charAt(0)] ?? [
    ...names,
    ...titles,
    ...people.map((p) => p.display_name),
  ]
  const name = value.replace(/^[@#]/, '')
  return !all.some((other) => bare(other).startsWith(name) && bare(other) !== name)
}

/** The filters that are typed in full become chips, and leave the field. Null when there is none. */
export function settled(
  set: string,
  typed: string,
  filters: readonly Filter[],
  people: readonly Person[],
  conversations: readonly Conversation[],
): { set: string; typed: string } | null {
  const before = joined(set, '').length
  const done = filters.filter((f) => {
    // One that means nothing stays where it can be put right.
    if (f.start < before || f.problem) return false
    const after = typed.slice(f.end - before)
    return /^\s/.test(after) ? !mayGoOn(f, after, people) : isWhole(f, people, conversations)
  })
  if (done.length === 0) return null
  let left = typed
  for (const f of [...done].sort((a, b) => b.start - a.start)) {
    left = left.slice(0, f.start - before) + left.slice(f.end - before).replace(/^\s/, '')
  }
  // The same person or place twice is one chip.
  const have = chipsOf(set, filters).map(chipLabel)
  const more = done.filter((f, i) => ![...have, ...done.slice(0, i).map(chipLabel)].includes(chipLabel(f)))
  return { set: [...(set ? [set] : []), ...more.map(asChip)].join(' '), typed: left }
}

/** The usual days. Which they are, the worker says: it is told where the person is. */
export const DAYS: readonly { label: string; filter: string }[] = [
  { label: 'Today', filter: 'on:today' },
  { label: 'Yesterday', filter: 'on:yesterday' },
  { label: 'Last 7 days', filter: 'after:7d' },
  { label: 'Last 30 days', filter: 'after:30d' },
]

export const HAS: readonly { label: string; filter: string }[] = [
  { label: 'Link', filter: 'has:link' },
  { label: 'File', filter: 'has:file' },
  { label: 'Pin', filter: 'has:pin' },
]

/** Who or where a chip can be about, by what is typed in it. */
export function peopleFor(people: readonly Person[], text: string): Person[] {
  const words = bare(text.trim().replace(/^@/, ''))
  return people.filter((p) => bare(p.name).includes(words) || bare(p.display_name).includes(words))
}

/** Of a conversation of several people nothing short could stand in the text: it is not offered. */
export function placesFor(conversations: readonly Conversation[], me: string, text: string) {
  const words = bare(text.trim().replace(/^[#@]/, ''))
  return conversations.flatMap((c) => {
    const [other, ...more] = c.kind === 'direct' ? c.people.filter((p) => p.name !== me) : []
    if (more.length > 0 || !bare(c.title).includes(words)) return []
    const name = c.kind === 'direct' ? `@${(other ?? c.people[0])?.name}` : `#${c.title}`
    return [{ conversation: c, filter: `in:${name}` }]
  })
}

/** Where the words alone lead: conversations, then people one has none with yet. */
export function goTo(
  conversations: readonly Conversation[],
  people: readonly Person[],
  words: string,
  most = 3,
): { conversations: Conversation[]; people: Person[] } {
  const text = bare(words.replace(/^[#@]/, ''))
  if (!text) return { conversations: [], people: [] }
  // What begins with it stands first.
  const near = (a: string, b: string) => Number(bare(b).startsWith(text)) - Number(bare(a).startsWith(text))
  const talks = conversations
    .filter((c) => bare(c.title).includes(text))
    .sort((a, b) => Number(a.archived) - Number(b.archived) || near(a.title, b.title))
    .slice(0, most)
  const direct = new Set(
    talks.filter((c) => c.kind === 'direct' && c.people.length <= 2).flatMap((c) => c.people.map((p) => p.name)),
  )
  const others = peopleFor(people, text)
    .filter((p) => p.active && p.in_chat && !p.me && !direct.has(p.name))
    .sort((a, b) => near(a.display_name, b.display_name))
    .slice(0, most - talks.length)
  return { conversations: talks, people: others }
}

/** Whose name the last word begins, while it is typed: `from:b` is nobody yet. */
export function begunNames(
  query: string,
  filters: readonly Filter[],
  people: readonly Person[],
  conversations: readonly Conversation[],
): string[] {
  const last = filters.find((f) => f.problem && f.end === query.length && (f.is === 'from' || f.is === 'in'))
  if (!last) return []
  const value = bare(writtenIn(last)).replace(/^["“”„]/, '')
  const begins = (name: string) => bare(name).startsWith(value.replace(/^[@#]/, ''))
  const persons = value.startsWith('#') ? [] : people.filter((p) => begins(p.name) || begins(p.display_name))
  const channels = last.is === 'from' || value.startsWith('@') ? [] : conversations.filter((c) => c.kind !== 'direct')
  return [
    ...channels.filter((c) => begins(c.title)).map((c) => `#${c.title}`),
    ...persons.map((p) => p.display_name),
  ].slice(0, 3)
}

/** Why there is nothing: "Nothing for “refund” from Bia, with a file." */
export function nothing(query: string, filters: readonly Filter[]): string {
  const problems = filters.flatMap((f) => (f.problem ? [f.problem] : []))
  if (problems.length > 0) return problems.join(' ')
  const words = without(query, filters)
  const says = filters.map((f) => f.says).join(', ')
  return `Nothing${words ? ` for “${words}”` : ''}${says ? ` ${says}` : ''}.`
}

/** What is marked in what was found: words, and what stands in quotes as one. */
export function looked(words: string): string[] {
  return [...words.matchAll(/(-?)"([^"]*)"?|(\S+)/g)].flatMap(([, not, whole, word]) => {
    if (not || word?.startsWith('-')) return []
    const text = bare(whole ?? word ?? '').trim()
    return text ? [text] : []
  })
}

export interface Piece {
  text: string
  marked: boolean
}

/** The part of a text around the first word that was looked for, in pieces, so that the words can be marked. */
export function snippet(text: string, words: readonly string[]): Piece[] {
  const flat = bare(text)
  // Only then does a place in one text mean the same place in the other.
  const marks =
    flat.length !== text.length
      ? []
      : words
          .flatMap((w) => {
            const at = flat.indexOf(w)
            return at < 0 ? [] : [{ at, end: at + w.length }]
          })
          .sort((a, b) => a.at - b.at)
  if (marks.length === 0) return [{ text, marked: false }]
  let at = marks[0].at > 40 ? text.lastIndexOf(' ', marks[0].at - 24) + 1 : 0
  const pieces: Piece[] = at > 0 ? [{ text: '…', marked: false }] : []
  for (const m of marks) {
    // One word inside another is marked once.
    if (m.at < at) continue
    pieces.push({ text: text.slice(at, m.at), marked: false }, { text: text.slice(m.at, m.end), marked: true })
    at = m.end
  }
  return [...pieces, { text: text.slice(at), marked: false }].filter((p) => p.text)
}

/** The last searches, with this one first. */
export const remembered = (before: readonly string[], query: string, most = 5): string[] => {
  const one = query.trim().replace(/\s+/g, ' ')
  return one ? [one, ...before.filter((q) => q !== one)].slice(0, most) : [...before]
}
