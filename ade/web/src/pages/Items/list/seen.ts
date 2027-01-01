import { type Place, placeKey } from '../api/places'
import type { ChoicesAnswer, ItemRow, Person } from '../types'

export type Choice = ChoicesAnswer['choices'][number]
/** With its host: another one can have the same id for somebody else. */
type SeenPerson = Choice & Pick<Place, 'host'>

/**
 * What the rows so far have named. Kept while the filters change: a list of
 * one author's items would otherwise offer only that author.
 */
export interface Seen {
  places: Place[]
  author: SeenPerson[]
  assignee: SeenPerson[]
  label: Choice[]
}

export const NOTHING_SEEN: Seen = {
  places: [],
  author: [],
  assignee: [],
  label: [],
}

function added<Entry>(
  before: Entry[],
  found: Iterable<Entry>,
  key: (entry: Entry) => string,
): Entry[] {
  const all = new Map(before.map((entry) => [key(entry), entry]))
  for (const entry of found)
    if (!all.has(key(entry))) all.set(key(entry), entry)
  return all.size === before.length
    ? before
    : [...all.values()].sort((a, b) => key(a).localeCompare(key(b)))
}

const byId = ({ id }: Choice) => id.toLowerCase()
const byPerson = (one: SeenPerson) => `${byId(one)}\n${one.host}`
const choice =
  (host: string) =>
  ({ id, name, avatar_url }: Person): SeenPerson => ({
    id,
    name,
    avatar_url,
    host,
  })

/** The same object when there is nothing new. */
export function remember(seen: Seen, rows: readonly ItemRow[]): Seen {
  const next: Seen = {
    places: added(
      seen.places,
      rows.map(({ scope, host }) => ({ scope, host })),
      placeKey,
    ),
    author: added(
      seen.author,
      rows.flatMap(({ author, host }) =>
        author ? [choice(host)(author)] : [],
      ),
      byPerson,
    ),
    assignee: added(
      seen.assignee,
      rows.flatMap(({ assignees, host }) =>
        (assignees ?? []).map(choice(host)),
      ),
      byPerson,
    ),
    // Without a worker's own list a label goes by its name.
    label: added(
      seen.label,
      rows.flatMap(({ labels }) =>
        (labels ?? []).map(({ name, color }) => ({ id: name, name, color })),
      ),
      byId,
    ),
  }
  return Object.keys(next).some(
    (name) => next[name as keyof Seen] !== seen[name as keyof Seen],
  )
    ? next
    : seen
}
