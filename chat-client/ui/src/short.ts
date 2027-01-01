/** What people are called where the team talks: by their first name, or by all of it when somebody else has the same. */

import type { PersonRef } from './api'
import { firstName, wordsOf } from './telling'

type Named = Pick<PersonRef, 'name' | 'display_name'>

/** Each message asks for them: they are read once for each list of people. */
const read = new WeakMap<readonly Named[], ReadonlyMap<string, string>>()

export function shortNames(people: readonly Named[]): ReadonlyMap<string, string> {
  const known = read.get(people)
  if (known) return known
  const having = new Map<string, number>()
  for (const { display_name } of people) {
    const first = firstName(display_name).toLowerCase()
    having.set(first, (having.get(first) ?? 0) + 1)
  }
  const all = new Map(
    people.map(({ name, display_name }) => {
      const first = firstName(display_name)
      return [name, having.get(first.toLowerCase()) === 1 ? first : display_name]
    }),
  )
  read.set(people, all)
  return all
}

/** The last words of a conversation, under its name: "Caio: the one from this morning", "You: See you at three". */
export function lastWords(
  last: { person: Named; mine: boolean; text: string },
  /** Between two, who is not the person themselves is the one the row is called after. */
  two: boolean,
  people: readonly Named[],
): string {
  const short = shortNames(people)
  const words = wordsOf(
    { text: last.text, files: [] },
    people.map((p) => ({ name: p.name, display_name: short.get(p.name) ?? p.display_name })),
  )
  if (last.mine) return `You: ${words}`
  return two ? words : `${short.get(last.person.name) ?? firstName(last.person.display_name)}: ${words}`
}

/** Who wrote in a thread, each once, as they came: "Ana, Caio, Dani and Bia". */
export function whoWrote(
  messages: readonly { person: Named; app?: { name: string } | null }[],
  people: readonly Named[],
  most = 4,
): string {
  const short = shortNames(people)
  const names = [
    ...new Set(messages.map((m) => m.app?.name ?? short.get(m.person.name) ?? firstName(m.person.display_name))),
  ]
  if (names.length <= 1) return names[0] ?? ''
  if (names.length <= most) return `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`
  return `${names.slice(0, most - 1).join(', ')} and ${names.length - most + 1} others`
}

/** What a conversation is called where there is little room: of several people by their first names, "Bia, Caio". */
export function shortTitle(
  c: { kind: string; title: string; people: readonly Named[] },
  me: string | undefined,
  people: readonly Named[],
): string {
  const others = c.people.filter((p) => p.name !== me)
  if (c.kind !== 'direct' || others.length < 2) return c.title
  const short = shortNames(people)
  return others.map((p) => short.get(p.name) ?? firstName(p.display_name)).join(', ')
}
