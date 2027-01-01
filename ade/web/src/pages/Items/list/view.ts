// From T3 Code (MIT), see ade/NOTICE.
import { type Place, placeKey } from '../api/places'
import type { WorkerSource } from '../api/queries'
import type {
  ItemFilters,
  ItemKind,
  ListRequest,
  Mine,
  Sort,
  StateFilter,
} from '../types'
import type { ParsedQuery } from './query'

/** The last four are worked out here, on the rows that are loaded. */
export type ListSort =
  | 'updated'
  | 'newest'
  | 'oldest'
  | 'ready'
  | 'blocked'
  | 'largest'
  | 'smallest'

/** What somebody has set the list to: kept, and saved under a name. */
export interface View {
  /** `all`: also what has nothing to do with me, in the chosen places. */
  mine: Mine | 'all'
  state: StateFilter
  source: { worker: string; id: string } | null
  places: Place[]
  filters: ItemFilters
  query: string
  sort: ListSort
}

export const defaultView = (kind: ItemKind): View => ({
  mine: 'any',
  state: 'open',
  source: null,
  places: [],
  filters: {},
  query: '',
  sort: kind === 'pull_request' ? 'ready' : 'updated',
})

const MINE: View['mine'][] = ['author', 'review', 'assignee', 'any', 'all']
const STATES: StateFilter[] = ['open', 'closed', 'merged', 'all']

const oneOf = <Value>(known: readonly Value[], value: unknown) =>
  known.find((one) => one === value)

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const isPlace = (value: unknown): value is Place =>
  isObject(value) &&
  typeof value.host === 'string' &&
  typeof value.scope === 'string'

const REVIEWS = ['approved', 'changes_requested', 'waiting', 'none'] as const
const CHECKS = ['passed', 'failed', 'running'] as const

function filtersFrom(kept: Record<string, unknown>): ItemFilters {
  const words = (value: unknown) =>
    Array.isArray(value)
      ? value.filter((one) => typeof one === 'string' && one)
      : []
  const word = (value: unknown) =>
    typeof value === 'string' && value ? value : undefined
  const all = {
    author: word(kept.author),
    assignee: word(kept.assignee),
    reviewer: word(kept.reviewer),
    labels: words(kept.labels),
    not_labels: words(kept.not_labels),
    draft: typeof kept.draft === 'boolean' ? kept.draft : undefined,
    review: oneOf(REVIEWS, kept.review),
    checks: oneOf(CHECKS, kept.checks),
  } satisfies { [Name in keyof Required<ItemFilters>]: unknown }
  return Object.fromEntries(
    Object.entries(all).filter(
      ([, value]) =>
        value !== undefined && !(Array.isArray(value) && value.length === 0),
    ),
  )
}

/**
 * A view as it was kept, perhaps by another version of the console: what is
 * missing or has another form is as usual.
 */
export function viewFrom(kind: ItemKind, kept: unknown): View {
  const usual = defaultView(kind)
  if (!isObject(kept)) return usual
  const { mine, state, source, places, filters, query, sort } = kept
  return {
    mine: oneOf(MINE, mine) ?? usual.mine,
    state: oneOf(STATES, state) ?? usual.state,
    source:
      isObject(source) &&
      typeof source.worker === 'string' &&
      typeof source.id === 'string'
        ? { worker: source.worker, id: source.id }
        : null,
    places: Array.isArray(places) ? places.filter(isPlace) : [],
    filters: isObject(filters) ? filtersFrom(filters) : {},
    query: typeof query === 'string' ? query : '',
    sort: oneOf(Object.keys(ASKED_AS) as ListSort[], sort) ?? usual.sort,
  }
}

const NOTHING_TYPED: ParsedQuery = { text: '', filters: {}, dropped: [] }

const ASKED_AS: Record<ListSort, Sort> = {
  updated: 'updated',
  newest: 'created',
  oldest: 'oldest',
  ready: 'updated',
  blocked: 'updated',
  largest: 'updated',
  smallest: 'updated',
}

export const sortsLoadedRows = (sort: ListSort) =>
  sort === 'ready' ||
  sort === 'blocked' ||
  sort === 'largest' ||
  sort === 'smallest'

const union = (a: readonly string[] = [], b: readonly string[] = []) => [
  ...new Set([...a, ...b]),
]

/** What is typed outranks the menu; labels of both count together. */
export function filtersOf(view: View, typed: ParsedQuery): ItemFilters {
  const labels = union(view.filters.labels, typed.filters.labels)
  const not = union(view.filters.not_labels, typed.filters.not_labels)
  const { labels: _, not_labels: __, ...menu } = view.filters
  const { labels: ___, not_labels: ____, ...words } = typed.filters
  return {
    ...menu,
    ...words,
    ...(labels.length > 0 ? { labels } : {}),
    ...(not.length > 0 ? { not_labels: not } : {}),
  }
}

export const mineOf = (view: View, typed: ParsedQuery) =>
  typed.mine ?? view.mine

/** "Everything" of a whole service is no list: it takes places. */
export const needsPlaces = (view: View, typed: ParsedQuery) =>
  mineOf(view, typed) === 'all' && view.places.length === 0

export function requestOf(
  kind: ItemKind,
  view: View,
  typed: ParsedQuery,
): Omit<ListRequest, 'cursor' | 'fresh' | 'places'> {
  // The rows to choose a place from.
  if (needsPlaces(view, typed))
    return requestOf(kind, defaultView(kind), NOTHING_TYPED)
  const mine = mineOf(view, typed)
  const filters = filtersOf(view, typed)
  return {
    kind,
    state: view.state,
    sort: ASKED_AS[view.sort],
    ...(mine === 'all' ? {} : { mine }),
    ...(view.source ? { sources: [view.source.id] } : {}),
    ...(Object.keys(filters).length > 0 ? { filters } : {}),
    ...(typed.text ? { search: typed.text } : {}),
  }
}

/** How many things are set in the menu. */
export const filterCount = ({ mine, state, source, places, filters }: View) =>
  Number(mine !== 'any') +
  Number(state !== 'open') +
  Number(source !== null) +
  places.length +
  Object.values(filters).reduce<number>(
    (count, value) => count + (Array.isArray(value) ? value.length : 1),
    0,
  )

export const isNarrowed = (view: View) =>
  filterCount(view) > 0 || view.query.trim() !== ''

/** Everything back but the order, which hides nothing. */
export const cleared = (kind: ItemKind, view: View): View => ({
  ...defaultView(kind),
  sort: view.sort,
})

/** The view with one filter set, or without it. */
export function withFilter<Name extends keyof ItemFilters>(
  view: View,
  name: Name,
  value: ItemFilters[Name] | undefined,
): View {
  const { [name]: _, ...filters } = view.filters
  const gone = value === undefined || (Array.isArray(value) && !value.length)
  return {
    ...view,
    filters: gone ? filters : { ...filters, [name]: value },
  }
}

export const sameView = (a: View, b: View) =>
  JSON.stringify(ordered(a)) === JSON.stringify(ordered(b))

const ordered = ({ filters, places, ...view }: View) => [
  view.mine,
  view.state,
  view.source?.worker,
  view.source?.id,
  view.query.trim(),
  view.sort,
  places.map(placeKey).sort(),
  Object.entries(filters).sort(([a], [b]) => a.localeCompare(b)),
]

/** What a source has to have in `filters` or `states`. */
export interface Ability {
  in: 'filters' | 'states'
  name: string
}

/**
 * Which sources can't do it. `everywhere`: nobody can, so it is grey; else it
 * can be chosen, and says who is left out.
 */
export function lacking(
  sources: readonly WorkerSource[],
  { in: list, name }: Ability,
): { everywhere: boolean; names: string[] } {
  const without = sources.filter((source) => !source[list].includes(name))
  return {
    everywhere: sources.length > 0 && without.length === sources.length,
    names: [...new Set(without.map((source) => source.name))],
  }
}
