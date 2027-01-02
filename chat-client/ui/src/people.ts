/** What a page says of people, from what the worker knows of them. */

import type { Conversation, Person, Prefs, Quiet } from './api'

/** Said wherever something is set that others see. */
export const SERVER_SEES =
  "Your team's server sees your status, when you are active and when you paused notifications. It does not see what you save, star or are reminded of."

/** Whether the dot beside a face is full. Null: nothing is known of them, so there is none. */
export function presence(person: Person | undefined, known: boolean): 'active' | 'away' | null {
  if (!known || !person?.active || !person.in_chat) return null
  return person.active_now ? 'active' : 'away'
}

/** Over the field of a direct message: who of it takes no notices now. */
export function pausedWords(conversation: Conversation, people: readonly Person[]): string | null {
  if (conversation.kind !== 'direct') return null
  const paused = people.filter((p) => p.paused && !p.me && conversation.people.some((x) => x.name === p.name))
  if (paused.length === 0) return null
  // The conversation has their whole name; two in a group may share the first one.
  const [first, second] = paused.map((p) => p.display_name)
  if (paused.length > 2) return `${paused.length} of them have paused notifications.`
  if (second) return `${first} and ${second} have paused notifications.`
  return `${conversation.people.length <= 2 ? first.split(/\s+/)[0] : first} has paused notifications.`
}

/** A status, and until when it is: "In a meeting, until 15:30". */
export const untilWords = (text: string, until: string | null | undefined): string =>
  !until ? text : text ? `${text}, until ${until}` : `Until ${until}`

/** The conversation of a person with nobody else: their own notes. */
export const isNotes = (c: Conversation | undefined): boolean => c?.kind === 'direct' && c.people.length === 1

/** The channels that this person and somebody else are both in, by name. */
export const inCommon = (conversations: readonly Conversation[], name: string): Conversation[] =>
  conversations
    .filter((c) => c.kind !== 'direct' && c.member && !c.archived && c.people.some((p) => p.name === name))
    .sort((a, b) => a.title.localeCompare(b.title))

/** Words that people put a comma between. */
export const keywordsIn = (text: string): string[] =>
  text
    .split(',')
    .map((word) => word.trim().replace(/\s+/g, ' '))
    .filter(Boolean)

export const DAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']

/** What quiet hours begin with: the evenings and nights of who works from Monday to Friday. */
export const quietOf = (prefs: Prefs, zone: string): Quiet => ({
  ...(prefs.quiet ?? { days: [1, 2, 3, 4, 5], from: '19:00', to: '08:00' }),
  zone,
})

export const withDay = (quiet: Quiet, day: number, on: boolean): Quiet => ({
  ...quiet,
  days: [...quiet.days.filter((d) => d !== day), ...(on ? [day] : [])].sort((a, b) => a - b),
})

/** They begin on one day and end on the next. */
export const overNight = ({ from, to }: Pick<Quiet, 'from' | 'to'>) => to <= from
