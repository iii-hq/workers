/** How Activity, Later and the files of a conversation say what they show. The same words in both pages. */

import type { ActivityItem, Conversation, LaterItem, Message, Person, PersonRef } from './api'
import { calledBy, namedAt } from './names'
import { plain } from './plain'

export const firstName = (name: string) => name.split(' ')[0] || name

type Named = Pick<PersonRef, 'name' | 'display_name'>

/** The people it names as the conversation shows them: "@Ana Souza" for `@ana`. */
function named(text: string, people: readonly Named[]): string {
  if (!text.includes('@') || people.length === 0) return text
  const called = calledBy(people)
  let out = ''
  let at = 0
  for (const { index } of text.matchAll(/(?<![\p{L}\p{N}@_.-])@/gu)) {
    const found = index < at ? null : namedAt(text, index + 1, called)
    const person = found && people.find((p) => p.name === found.name)
    if (!person) continue
    out += `${text.slice(at, index)}@${person.display_name}`
    at = index + 1 + found.length
  }
  return out + text.slice(at)
}

/** What a message says in one line, or else what it carries. */
export const wordsOf = (m: Pick<Message, 'text' | 'files'>, people: readonly Named[] = []) =>
  named(plain(m.text), people) || m.files.map((f) => f.name).join(', ')

/** A place in a row: "#launch", or "direct message with Bia Ramos" where `beside` does not say so already. */
export function place(kind: Conversation['kind'] | null, title: string | null, beside = ''): string {
  if (kind !== 'direct') return `#${title ?? ''}`
  if (title === NOTES) return title
  return title && title !== beside ? `direct message with ${title}` : 'direct message'
}

/** As the worker calls the conversation with oneself. */
const NOTES = 'Notes to yourself'

const TOPIC = 'said what this channel is for: '

/**
 * What somebody changed in a conversation, after their name: "added Ana Souza" is "added you" to Ana. `topic` is what
 * they wrote there, to be shown as words of theirs.
 */
export function changeOf(
  happened: string,
  people: readonly Pick<Person, 'display_name' | 'me'>[],
): { says: string; topic: string } {
  if (happened.startsWith(TOPIC)) return { says: TOPIC, topic: happened.slice(TOPIC.length) }
  const me = people.find((p) => p.me)?.display_name
  const [, what, names] = /^(created #\S+ and added |added |removed )(.+)$/.exec(happened) ?? []
  // Of two with one name nobody knows which of them it was.
  if (!names || !me || people.filter((p) => p.display_name === me).length > 1) return { says: happened, topic: '' }
  const told = names.split(/(, | and )/).map((name) => (name === me ? 'you' : name))
  return { says: what + told.join(''), topic: '' }
}

const inPlace = (it: ActivityItem) => (it.conversation_kind === 'direct' ? 'in a direct message' : `in #${it.title}`)

/** After the first one's name: "and Caio", "and 3 others". */
function beside(people: readonly PersonRef[]): string {
  if (people.length < 2) return ''
  return people.length === 2 ? `and ${firstName(people[1].display_name)} ` : `and ${people.length - 1} others `
}

/** After the name of who did it: "named you in #launch". */
export function did(it: ActivityItem): string {
  switch (it.kind) {
    case 'mention':
      return `named you ${inPlace(it)}`
    case 'everyone':
      return `named everyone ${inPlace(it)}`
    case 'answer':
      return `answered in ${it.own_thread ? 'your' : 'a'} thread ${inPlace(it)}`
    case 'keyword':
      return `wrote your word “${it.word}” ${inPlace(it)}`
    case 'reaction':
      return `${beside(it.people)}reacted ${it.emoji.join(' ')} ${inPlace(it)}`
  }
}

/** What a row of Later says of its message when it can not be read. */
export const GONE = {
  deleted: 'This message was deleted',
  left: 'You can not read this message any more',
} as const

/** The words of a row of Later. */
export const laterWords = (it: LaterItem, people: readonly Named[] = []) =>
  it.gone ? GONE[it.gone] : wordsOf(it.message ?? { text: it.text ?? '', files: [] }, people)

/** Where it is from: "#launch", "direct message", "to yourself". */
export const laterPlace = (it: LaterItem) =>
  it.message || it.gone ? (it.title === null ? '' : place(it.kind, it.title)) : 'to yourself'

/** What brings a row of Later back that was taken out, as calls of the worker. */
export function bringBack(
  it: Pick<LaterItem, 'id' | 'saved' | 'reminder' | 'text' | 'conversation' | 'done'>,
): { name: string; payload: Record<string, unknown> }[] {
  const { id, saved, reminder, text, conversation, done } = it
  const calls: { name: string; payload: Record<string, unknown> }[] = []
  if (saved !== null) calls.push({ name: 'saved::set', payload: { message: id, on: true, at: saved } })
  if (reminder !== null) {
    const of = text === null ? { message: id } : { id, text, ...(conversation ? { conversation } : {}) }
    calls.push({ name: 'reminder::add', payload: { ...of, at: reminder, back: true } })
  }
  if (done) calls.push({ name: 'reminder::done', payload: { id, done: true } })
  return calls
}

/**
 * The rows of a list that was read again, with the ones that were done with since it is open in the places they had:
 * they show how to undo it.
 */
export function inPlaceOf<T extends { id: string }>(
  before: readonly T[],
  now: readonly T[],
  kept: ReadonlySet<string>,
) {
  const rows = now.filter((it) => !kept.has(it.id))
  before.forEach((it, i) => {
    if (!kept.has(it.id)) return
    const above = before
      .slice(0, i)
      .reverse()
      .find((other) => rows.some((row) => row.id === other.id))
    rows.splice(above ? rows.findIndex((row) => row.id === above.id) + 1 : 0, 0, it)
  })
  return rows
}
