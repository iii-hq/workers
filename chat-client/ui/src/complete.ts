/** People, channels, emoji and commands while their names are written: what is offered over the field. */

import type { Command, Conversation, Person, TeamEmoji } from './api'
import { begin, commandsFor } from './commands'
import { completeEmoji, FEW, type Known } from './emoji'

export interface Choice {
  key: string
  /** Takes the place of the word that was begun. */
  insert: string
  label: string
  hint: string
  person?: Person
  team?: TeamEmoji
  emoji?: string
  command?: boolean
  /** How many people get a notice of it. */
  tells?: number
}

const MOST = 6

/** What stands over the list. */
export const LISTS: Record<string, string> = { '@': 'People', '#': 'Channels', ':': 'Emoji', '/': 'Commands' }

export interface Around {
  conversation: Conversation
  people: readonly Person[]
  conversations: readonly Conversation[]
  /** The team's own. */
  emoji: readonly TeamEmoji[]
  /** Those that everybody has; without them the usual ones. */
  known?: Known
  commands: readonly Command[] | null
  /** The team's server knows who is active. */
  presence: boolean
}

/** The word at the caret, when it is one that can be completed. */
export function wordAt(text: string, caret: number): { start: number; mark: string; query: string } | null {
  const before = text.slice(0, caret)
  if (/^\/[a-z-]*$/i.test(before) && caret === text.length) return { start: 0, mark: '/', query: before.slice(1) }
  const found = /(?:^|[\s(])([@#:])([\p{L}\p{N}_.+-]*)$/u.exec(before)
  return found && { start: caret - found[1].length - found[2].length, mark: found[1], query: found[2].toLowerCase() }
}

/** Without accents: `joao` finds João. */
const bare = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** Who else is in a conversation and gets a notice of `@channel`, or of `@here`. */
export function told(conversation: Conversation, people: readonly Person[], here: boolean): number {
  const inside = new Set(conversation.people.map((p) => p.name))
  return people.filter((p) => inside.has(p.name) && !p.me && p.active && (!here || p.active_now)).length
}

export const peopleWords = (n: number) => `${n} ${n === 1 ? 'person' : 'people'}`

function persons({ conversation, people: all, presence }: Around, query: string): Choice[] {
  const inside = new Set(conversation.people.map((p) => p.name))
  const wanted = bare(query)
  const matching = all
    .filter((p) => p.active && !p.me && (conversation.kind !== 'direct' || inside.has(p.name)))
    .filter((p) =>
      [p.name, ...p.display_name.split(/\s+/), p.display_name].some((word) => bare(word).startsWith(wanted)),
    )
    .sort((a, b) => Number(inside.has(b.name)) - Number(inside.has(a.name)))
  const called = new Map<string, number>()
  for (const p of matching) called.set(p.display_name, (called.get(p.display_name) ?? 0) + 1)
  const found = matching.slice(0, MOST).map((p) => {
    const where = inside.has(p.name) ? 'In this conversation' : 'Not in this channel'
    // Two of the same name are told apart by what is written.
    const twins = (called.get(p.display_name) ?? 0) > 1
    return {
      key: p.name,
      insert: `@${p.name} `,
      label: p.display_name,
      hint: twins ? `@${p.name}, ${where[0].toLowerCase()}${where.slice(1)}` : where,
      person: p,
    }
  })
  if (conversation.people.length <= 2) return found.slice(0, MOST)
  const groups: Choice[] = []
  if (['channel', 'everyone', 'all'].some((word) => word.startsWith(query))) {
    const tells = told(conversation, all, false)
    groups.push({
      key: '*',
      insert: '@channel ',
      label: '@channel',
      hint: `Everyone here, ${peopleWords(tells)}`,
      tells,
    })
  }
  if (presence && 'here'.startsWith(query)) {
    const tells = told(conversation, all, true)
    groups.push({
      key: 'here',
      insert: '@here ',
      label: '@here',
      hint: `Who is active now, ${peopleWords(tells)}`,
      tells,
    })
  }
  return [...found.slice(0, MOST - groups.length), ...groups]
}

export function choicesFor(around: Around, text: string, caret: number): Choice[] {
  const word = wordAt(text, caret)
  if (!word) return []
  const { mark, query } = word
  if (mark === '/') {
    return commandsFor(text, around.commands ?? []).map((c) => ({
      key: c.name,
      insert: begin(c),
      label: c.shown,
      hint: c.about,
      command: true,
    }))
  }
  if (mark === '@') return persons(around, query)
  if (mark === '#') {
    return (
      around.conversations
        .filter((c) => c.kind !== 'direct' && !c.archived && bare(c.title).startsWith(bare(query)))
        // Who reads an open channel may not be in a private one: its name is not for everybody.
        .filter((c) => c.kind === 'open' || around.conversation.kind !== 'open')
        .slice(0, MOST)
        .map((c) => ({ key: c.id, insert: `#${c.title} `, label: `#${c.title}`, hint: c.topic }))
    )
  }
  return completeEmoji(query, around.emoji, around.known ?? FEW, MOST).map((found): Choice => {
    const label = `:${found.name}:`
    if ('team' in found) return { key: label, insert: `${label} `, label, hint: 'Team', team: found.team }
    const { emoji, label: what } = found.emoji
    return { key: emoji, insert: `${emoji} `, label, hint: what === found.name ? '' : what, emoji }
  })
}

/** From so many on, the person is asked before they are all told. */
export const MANY = 10

/** The question before so many people get a notice; null when nobody has to be asked. */
export function asksBefore(
  text: string,
  conversation: Conversation,
  all: readonly Person[],
  presence: boolean,
): { title: string; words: string } | null {
  const found = tells(text, conversation, all, presence)
  if (!found || found.count < MANY) return null
  const where = conversation.kind === 'direct' ? conversation.title : `#${conversation.title}`
  const who = found.here ? 'everyone who is active now in' : 'everyone in'
  return { title: `Tell ${found.count} people?`, words: `${found.word} sends a notice to ${who} ${where}.` }
}

const EVERYONE = /(?<![\p{L}\p{N}])@(channel|everyone|all|here)(?![\p{L}\p{N}_-])/giu

/** Whom a text tells with one word, when it does: everyone who is there, or who is active now. */
export function tells(
  text: string,
  conversation: Conversation,
  all: readonly Person[],
  presence: boolean,
): { word: string; here: boolean; count: number } | null {
  // What is quoted tells nobody again.
  const words = [...text.replace(/^>.*$/gm, '').matchAll(EVERYONE)].map((found) => found[1].toLowerCase())
  if (words.length === 0) return null
  const word = words.find((w) => w !== 'here') ?? 'here'
  // A server that does not know who is active tells everyone.
  const here = word === 'here' && presence
  return { word: `@${word}`, here, count: told(conversation, all, here) }
}
