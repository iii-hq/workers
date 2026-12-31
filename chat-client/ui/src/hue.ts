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

/** By the name they have on the team, which never changes: a new display name keeps the colour. */
export function hueOf(name: string): Hue {
  let hash = 0x811c9dc5
  for (const letter of name) hash = Math.imul(hash ^ (letter.codePointAt(0) as number), 0x01000193)
  // Short names that end alike would else fall on the same few.
  hash = Math.imul(hash ^ (hash >>> 16), 0x85ebca6b)
  hash = Math.imul(hash ^ (hash >>> 13), 0xc2b2ae35)
  return OF_PEOPLE[((hash ^ (hash >>> 16)) >>> 0) % OF_PEOPLE.length]
}
