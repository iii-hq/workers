/** Where a message can be passed on to. Both pages ask for it. */

import type { Conversation, Person } from './api'

/** So many at a time. */
export const MOST = 5

export interface Place {
  /** As `message::forward` takes it: a conversation, or `@name` for a person nothing was written to yet. */
  to: string
  title: string
  /** Everyone on the team can read it. */
  open: boolean
  note?: string
  kind: Conversation['kind']
  person?: Person
}

/** Where a message can go, what was used last first, then the people nothing was written to. */
export function places(conversations: readonly Conversation[], people: readonly Person[]): Place[] {
  const known = [...conversations]
    .filter((c) => c.member && !c.archived && !c.blocked)
    .sort((a, b) => b.at - a.at)
    .map((c): Place => {
      const others = c.people.filter((p) => !people.some((q) => q.me && q.name === p.name))
      const alone = c.kind === 'direct' && others.length < 2
      return {
        to: c.id,
        title: c.title,
        open: c.kind === 'open',
        note: c.main ? 'everyone on the team' : undefined,
        kind: c.kind,
        person: alone ? people.find((p) => p.name === (others[0] ?? c.people[0])?.name) : undefined,
      }
    })
  const written = new Set(known.map((p) => p.person?.name))
  const others = people
    .filter((p) => p.active && p.in_chat && !written.has(p.name))
    .map((p): Place => ({ to: `@${p.name}`, title: p.display_name, open: false, kind: 'direct', person: p }))
  return [...known, ...others]
}

const bare = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** Each word begins a word of the place's name. */
export const matches = (place: Place, query: string) => {
  const words = bare(`${place.title} ${place.person?.name ?? ''}`).split(/[\s_.-]+/)
  return bare(query)
    .replace(/[#@]/g, ' ')
    .split(/[\s_.-]+/)
    .every((q) => words.some((w) => w.startsWith(q)))
}

/** As a sentence has it: "#launch", "Bia Ramos". */
const called = (place: Place) => (place.kind === 'direct' ? place.title : `#${place.title}`)

/** "#general, #launch and Bia Ramos", in the order of the list. */
export function nameAll(all: readonly Place[], chosen: readonly string[]): string {
  const names = all.filter((p) => chosen.includes(p.to)).map(called)
  const last = names.pop()
  return names.length > 0 ? `${names.join(', ')} and ${last}` : (last ?? '')
}

/** What is said of it. Without the server it waits on this machine, as every message does. */
export const forwarded = (names: string, online: boolean): string =>
  online ? `Forwarded to ${names}` : `Goes to ${names} once the server can be reached`

/** Where a message went, for who passed it on. */
export interface Went {
  names: string
  /** The conversation, when it is one and another than where the message is. */
  open: string | null
}

export function wentTo(
  all: readonly Place[],
  sent: readonly { to: string; conversation: string }[],
  from: string,
): Went | null {
  if (sent.length === 0) return null
  const [{ conversation }] = sent
  return {
    names: nameAll(
      all,
      sent.map((s) => s.to),
    ),
    open: sent.length > 1 || conversation === from ? null : conversation,
  }
}
