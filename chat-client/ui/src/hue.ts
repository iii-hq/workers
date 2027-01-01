/** The colour a person has everywhere, in the ADE as in the app: black letters on it, in both themes. */

export const HUES = {
  blue: '#62ADFF',
  cyan: '#17BCDF',
  teal: '#15C3AF',
  green: '#4BC56F',
  lime: '#94BA2F',
  yellow: '#CBA508',
  orange: '#F38C1C',
  red: '#F26A60',
  pink: '#F579B4',
  fuchsia: '#DD81E0',
  purple: '#BB8FFE',
  indigo: '#94A0FE',
} as const
export type Hue = keyof typeof HUES

/** Teal is the chat's own: what asks for the person is teal, so nobody has it. */
const OF_PEOPLE = (Object.keys(HUES) as Hue[]).filter((hue) => hue !== 'teal')

/** The one a name leans to, so that somebody of whom nothing else is known has a colour, too. */
function leaning(name: string): number {
  let hash = 0x811c9dc5
  for (const letter of name) hash = Math.imul(hash ^ (letter.codePointAt(0) as number), 0x01000193)
  // Short names that end alike would else fall on the same few.
  hash = Math.imul(hash ^ (hash >>> 16), 0x85ebca6b)
  hash = Math.imul(hash ^ (hash >>> 13), 0xc2b2ae35)
  return ((hash ^ (hash >>> 16)) >>> 0) % OF_PEOPLE.length
}

const given = new Map<string, Hue>()

/**
 * Gives the team its colours: nobody has another's while one is free. In the order they joined, so that who comes later
 * changes nobody's, and with those who left, whose messages are still there. True: somebody has another one now.
 */
export function paint(team: { name: string; joined_at?: string | null }[]): boolean {
  const order = [...team].sort(
    (a, b) => (a.joined_at ?? '').localeCompare(b.joined_at ?? '') || a.name.localeCompare(b.name),
  )
  const before = [...given].join()
  given.clear()
  const free = new Set<Hue>()
  for (const { name } of order) {
    if (free.size === 0) for (const hue of OF_PEOPLE) free.add(hue)
    let at = leaning(name)
    while (!free.has(OF_PEOPLE[at])) at = (at + 1) % OF_PEOPLE.length
    free.delete(OF_PEOPLE[at])
    given.set(name, OF_PEOPLE[at])
  }
  return [...given].join() !== before
}

/** By the name they have on the team, which never changes: a new display name keeps the colour. */
export const hueOf = (name: string): Hue => given.get(name) ?? OF_PEOPLE[leaning(name)]
