/** The list of conversations as the person arranged it: what stands where, in which order, and what is left out. */

import type { Conversation, Section } from './api'

export interface ListOptions {
  show: 'all' | 'unread'
  sort: 'recent' | 'name'
}

/** How it is shown on this device: nobody else has to do with it, and no other machine. */
export interface Kept extends ListOptions {
  /** The parts that are folded, by their ids. */
  folded: readonly string[]
}

/** What was kept, whatever is there by now. */
export function keptOf(value: unknown): Kept {
  const { show, sort, folded } = (value ?? {}) as Partial<Record<keyof Kept, unknown>>
  return {
    show: show === 'unread' ? 'unread' : 'all',
    sort: sort === 'name' ? 'name' : 'recent',
    folded: Array.isArray(folded) ? folded.filter((id) => typeof id === 'string') : [],
  }
}

export const turned = (folded: readonly string[], id: string): string[] =>
  folded.includes(id) ? folded.filter((other) => other !== id) : [...folded, id]

export interface ListPart {
  /** `starred`, `channels`, `directs`, or the id of a section of the person's own. */
  id: string
  title: string
  own: boolean
  rows: readonly Conversation[]
}

/** Something in it waits to be read, and the person did not say that they do not care. */
export const isNew = (c: Conversation): boolean => !c.archived && (c.muted ? calls(c) > 0 : c.unread > 0)

/** How often it calls the person: by name, or in a direct message at all. */
export const calls = (c: Conversation): number => (c.muted && c.kind === 'direct' ? 0 : c.mentions)

/** How many are unread, as its row counts them: of a muted one only what calls the person. */
export const countOf = (c: Conversation): number => (c.archived ? 0 : c.muted ? calls(c) : c.unread)

/** As people sort names: capitals and accents do not count, and 9 comes before 10. The iii app has no `Intl` for it. */
const sorted = (title: string) =>
  title
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/\d+/g, (digits) => digits.padStart(12, '0'))
function byName(a: Conversation, b: Conversation): number {
  const [x, y] = [sorted(a.title), sorted(b.title)]
  return x < y ? -1 : x > y ? 1 : 0
}
const ORDER = {
  recent: (a: Conversation, b: Conversation) => b.at - a.at || byName(a, b),
  name: byName,
}

/**
 * Whether it has a row at all: a channel nobody is in here is found by browsing. An archived one stays while it has to
 * tell of a change that was not saved.
 */
export const isListed = (c: Conversation): boolean =>
  c.kind === 'direct'
    ? !!c.last || c.unread > 0 || c.starred || c.section !== null
    : c.member && (!c.archived || !!c.bookmarks_refused)

/**
 * The parts of the list. `selected` is the conversation on screen, which is always there. Of the unread only, `stays`
 * are those that were read a moment ago.
 */
export function listed(
  all: readonly Conversation[],
  sections: readonly Section[],
  { show, sort }: ListOptions,
  selected: string | null,
  stays: ReadonlySet<string> = new Set(),
): ListPart[] {
  const rows = all
    .filter((c) => c.id === selected || (isListed(c) && (show === 'all' || isNew(c) || stays.has(c.id))))
    .sort(ORDER[sort])
  const own = new Set(sections.map((s) => s.id))
  const placeOf = (c: Conversation) => {
    if (c.starred) return 'starred'
    // A section that another machine removed a moment ago holds nothing any more.
    if (c.section && own.has(c.section)) return c.section
    return c.kind === 'direct' ? 'directs' : 'channels'
  }
  const part = (id: string, title: string): ListPart => ({
    id,
    title,
    own: own.has(id),
    rows: rows.filter((c) => placeOf(c) === id),
  })
  return [
    part('starred', 'Starred'),
    ...sections.map((s) => part(s.id, s.name)),
    part('channels', 'Channels'),
    part('directs', 'Direct messages'),
  ].filter((p) => p.rows.length > 0 || p.id === 'channels' || p.id === 'directs')
}

/**
 * Those on the team that nothing was written to, each once: with the conversation of the two when it was opened. It
 * stays at their place, for a row that moves as it is pressed is another one at the second click.
 */
export function notWrittenTo<P extends { name: string }>(
  people: readonly P[],
  all: readonly Conversation[],
): { person: P; conversation: Conversation | undefined }[] {
  const pairs = all.filter((c) => c.kind === 'direct' && c.people.length === 2)
  return people.flatMap((person) => {
    const conversation = pairs.find((c) => c.people.some((p) => p.name === person.name))
    return conversation && isListed(conversation) ? [] : [{ person, conversation }]
  })
}

/** The rows of a part that show: folded, only what is new and the one on screen. */
export const rowsOf = (part: ListPart, folded: readonly string[], selected: string | null): readonly Conversation[] =>
  folded.includes(part.id) ? part.rows.filter((c) => c.id === selected || isNew(c)) : part.rows

/** What was new since the person came to where they are: of the unread only, it stays until they go elsewhere. */
export interface Stays {
  at: string | null
  ids: ReadonlySet<string>
}

export function staying(before: Stays, selected: string | null, all: readonly Conversation[]): Stays {
  const now = all.filter(isNew).map((c) => c.id)
  if (before.at !== selected) return { at: selected, ids: new Set(now) }
  return now.every((id) => before.ids.has(id)) ? before : { at: selected, ids: new Set([...before.ids, ...now]) }
}
