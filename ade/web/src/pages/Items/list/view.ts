// From T3 Code (MIT), see ade/NOTICE.
import type { ItemKind, ListRequest, Sort } from '../types'

/** The last four are worked out here, on the rows that are loaded. */
export type ListSort =
  | 'updated'
  | 'newest'
  | 'oldest'
  | 'ready'
  | 'blocked'
  | 'largest'
  | 'smallest'

/** What somebody has set the list to. */
export interface View {
  source: { worker: string; id: string } | null
  query: string
  sort: ListSort
}

export const defaultView = (kind: ItemKind): View => ({
  source: null,
  query: '',
  sort: kind === 'pull_request' ? 'ready' : 'updated',
})

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

/**
 * A view as it was kept, perhaps by another version of the console: what is
 * missing or has another form is as usual.
 */
export function viewFrom(kind: ItemKind, kept: unknown): View {
  const usual = defaultView(kind)
  if (!isObject(kept)) return usual
  const { source, query, sort } = kept
  const sorts = Object.keys(ASKED_AS) as ListSort[]
  return {
    source:
      isObject(source) &&
      typeof source.worker === 'string' &&
      typeof source.id === 'string'
        ? { worker: source.worker, id: source.id }
        : null,
    query: typeof query === 'string' ? query : '',
    sort: sorts.find((one) => one === sort) ?? usual.sort,
  }
}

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

/** The words as the services search them. */
export const wordsOf = ({ query }: View) => query.trim().slice(0, 200).trim()

export function requestOf(
  kind: ItemKind,
  view: View,
): Omit<ListRequest, 'cursor' | 'fresh'> {
  const search = wordsOf(view)
  return {
    kind,
    state: 'open',
    sort: ASKED_AS[view.sort],
    mine: 'any',
    ...(view.source ? { sources: [view.source.id] } : {}),
    ...(search ? { search } : {}),
  }
}

export const isNarrowed = (view: View) =>
  view.source !== null || view.query.trim() !== ''

/** Everything back but the order, which hides nothing. */
export const cleared = (kind: ItemKind, view: View): View => ({
  ...defaultView(kind),
  sort: view.sort,
})
