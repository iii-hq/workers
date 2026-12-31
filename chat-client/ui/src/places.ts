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
