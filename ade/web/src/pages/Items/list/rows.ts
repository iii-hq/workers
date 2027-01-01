// From T3 Code (MIT), see ade/NOTICE.
import { type Place, samePlace } from '../api/places'
import type { WorkerSource } from '../api/queries'
import type {
  CheckCounts,
  Item,
  ItemFilters,
  ItemKind,
  ItemRow,
  Person,
  StateFilter,
} from '../types'
import type { ListSort } from './view'

export type GroupKey = 'authored' | 'review' | 'assigned' | 'others'

export interface Group {
  key: GroupKey | 'only'
  label?: string
  rows: ItemRow[]
}

const LABELS: Record<ItemKind, Record<GroupKey, string>> = {
  pull_request: {
    authored: 'Written by me',
    review: 'Waiting for my review',
    assigned: 'Assigned to me',
    others: 'Others',
  },
  issue: {
    authored: 'Opened by me',
    review: 'Waiting for my review',
    assigned: 'Assigned to me',
    others: 'Others',
  },
}

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase()

/** Who the person is where a row comes from, as its people are named there. */
export function meOf(
  row: ItemRow,
  sources: readonly WorkerSource[],
): string | null {
  const here = sources.filter(
    ({ worker, host, account }) =>
      worker === row.worker &&
      same(host, row.host) &&
      (!row.account || !account || row.account === account),
  )
  // With two accounts on one host nobody knows whose it is.
  return here.length === 1 ? (here[0].me ?? null) : null
}

const isMe = (person: Person | null | undefined, me: string | null) =>
  !!person && me !== null && same(person.id, me)

/** Each row in one group; what I wrote comes first. */
export function groupRows(
  kind: ItemKind,
  rows: readonly ItemRow[],
  sources: readonly WorkerSource[],
): Group[] {
  const groups: Record<GroupKey, ItemRow[]> = {
    authored: [],
    review: [],
    assigned: [],
    others: [],
  }
  for (const row of rows) {
    const me = meOf(row, sources)
    if (isMe(row.author, me)) groups.authored.push(row)
    else if (row.review?.wants_me) groups.review.push(row)
    else if (row.assignees?.some((person) => isMe(person, me)))
      groups.assigned.push(row)
    else groups.others.push(row)
  }
  return (Object.keys(groups) as GroupKey[])
    .filter((key) => groups[key].length > 0)
    .map((key) => ({ key, label: LABELS[kind][key], rows: groups[key] }))
}

/** A job that waits for a person holds nothing up: it never counts here. */
export function checksState(
  checks: CheckCounts | null | undefined,
): 'failed' | 'running' | 'passed' | null {
  if (!checks || checks.total === 0) return null
  if (checks.failed > 0) return 'failed'
  return checks.running > 0 ? 'running' : 'passed'
}

/** In a merge queue: nobody has to do anything any more. */
export const isQueued = ({ merge }: Pick<Item, 'merge'>) =>
  merge?.name === 'queued' || !!merge?.queue

/** What a merge waits for by itself, in the list and in the detail. */
export const waitsFor = (
  item: Pick<Item, 'merge'>,
  queued = isQueued(item),
): string | null =>
  item.merge?.state !== 'waiting'
    ? null
    : queued
      ? 'Waits its turn'
      : 'Waits for its checks'

const isOpen = ({ state }: Pick<Item, 'state'>) =>
  state.category === 'open' || state.category === 'draft'

/** What an open pull request can wait for; the first that fits is said. */
const WAITS_FOR = [
  'conflict',
  'failed_checks',
  'changes_requested',
  'draft',
  'my_review',
  'running_checks',
  'review',
  'behind',
  'queue',
  'checks',
  'ready',
  'blocked',
] as const
type WaitsFor = (typeof WAITS_FOR)[number]

/**
 * The same order for a worker that doesn't say it itself. The service knows
 * whether something can go in; of one that says nothing about it, checks and
 * reviews are all there is to go by.
 */
function ownWord(row: ItemRow): WaitsFor | null {
  const { state, review, merge } = row
  const checks = checksState(row.checks)
  if (merge?.state === 'conflict') return 'conflict'
  if (checks === 'failed') return 'failed_checks'
  if (review?.state === 'changes_requested') return 'changes_requested'
  if (state.category === 'draft') return 'draft'
  if (review?.wants_me) return 'my_review'
  if (checks === 'running') return 'running_checks'
  if (review?.state === 'waiting') return 'review'
  if (!merge)
    return checks === 'passed' && review?.state === 'approved' ? 'ready' : null
  if (merge.state === 'waiting') return isQueued(row) ? 'queue' : 'checks'
  return merge.state === 'unknown' ? null : merge.state
}

/** What a row says and is sorted by. A merge goes by a fresh read instead. */
export function waitsOn(row: ItemRow): WaitsFor | null {
  if (row.kind !== 'pull_request' || !isOpen(row)) return null
  return row.waits_for === undefined
    ? ownWord(row)
    : (WAITS_FOR.find((word) => word === row.waits_for) ?? null)
}

/** The service would take it, also one that waits for my review. */
function canGoIn(row: ItemRow): boolean {
  const checks = checksState(row.checks)
  return (
    waitsOn(row) === 'ready' ||
    (row.merge?.state === 'ready' &&
      checks !== 'failed' &&
      checks !== 'running')
  )
}

function readiness(row: ItemRow): number {
  if (!isOpen(row)) return 3
  if (waitsOn(row) === 'conflict') return 4
  if (row.state.category === 'draft') return 2
  if (canGoIn(row)) return 0
  return checksState(row.checks) === 'passed' ? 1 : 2
}

/**
 * What an author has to do comes first. The word is one of several things, or
 * known before its details are, so both count.
 */
function authorsTurn(row: ItemRow): number {
  if (!isOpen(row)) return 6
  const word = waitsOn(row)
  if (word === 'conflict') return 0
  if (word === 'changes_requested' || row.review?.state === 'changes_requested')
    return 1
  if (word === 'failed_checks' || checksState(row.checks) === 'failed') return 2
  if (row.state.category === 'draft') return 3
  return word === 'ready' || word === 'queue' || isQueued(row) ? 5 : 4
}

const sizeOf = ({ size }: ItemRow) =>
  size ? size.additions + size.deletions : null
const byUpdate = (a: ItemRow, b: ItemRow) =>
  Date.parse(b.updated_at) - Date.parse(a.updated_at)

/** By size; a row whose size isn't known yet stands last. */
const bySize = (direction: 1 | -1) => (a: ItemRow, b: ItemRow) => {
  const [left, right] = [sizeOf(a), sizeOf(b)]
  if (left === null || right === null)
    return Number(left === null) - Number(right === null)
  return direction * (left - right)
}

/**
 * Sorts the rows of one group. With words to search for, the best match comes
 * first, unless somebody chose an order by date or size.
 */
export function sortRows(
  rows: readonly ItemRow[],
  sort: ListSort,
  mine: boolean,
  text = '',
): ItemRow[] {
  const orders: Record<ListSort, (a: ItemRow, b: ItemRow) => number> = {
    updated: byUpdate,
    newest: (a, b) => Date.parse(b.created_at) - Date.parse(a.created_at),
    oldest: (a, b) => Date.parse(a.created_at) - Date.parse(b.created_at),
    ready: (a, b) => readiness(a) - readiness(b) || bySize(1)(a, b),
    blocked: (a, b) =>
      mine
        ? authorsTurn(a) - authorsTurn(b)
        : Number(!isOpen(a)) - Number(!isOpen(b)),
    largest: bySize(-1),
    smallest: bySize(1),
  }
  const searched =
    text && (sort === 'updated' || sort === 'ready' || sort === 'blocked')
  if (searched) {
    const scores = new Map(rows.map((row) => [row.id, matchScore(row, text)]))
    return [...rows].sort(
      (a, b) =>
        (scores.get(b.id) ?? 0) - (scores.get(a.id) ?? 0) || byUpdate(a, b),
    )
  }
  return [...rows].sort((a, b) => orders[sort](a, b) || byUpdate(a, b))
}

const fold = (text: string) =>
  text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().trim()

/** The service found it by something the row doesn't show. */
export const FOUND_ELSEWHERE = 10

/** How well what a row shows answers the words. */
export function matchScore(row: ItemRow, text: string): number {
  const wanted = fold(text)
  const title = fold(row.title)
  const words = wanted.split(/\s+/)
  const names = [fold(row.label), fold(row.key)]
  if (names.includes(wanted)) return 100
  if (title === wanted) return 90
  if (title.includes(wanted)) return 80
  const branch = fold(row.branch?.head ?? '')
  const author = fold(`${row.author?.name ?? ''} ${row.author?.id ?? ''}`)
  const scope = fold(row.scope)
  const isShown = words.every((word) =>
    [title, branch, author, scope, names[0]].some((part) =>
      part.includes(word),
    ),
  )
  // Before those that only mention its number.
  if (isShown && words.some((word) => names.includes(word))) return 75
  if (words.every((word) => title.includes(word))) return 70
  if (branch.includes(wanted)) return 60
  if (author.includes(wanted)) return 50
  if (scope.includes(wanted)) return 40
  // One word is in the title, another is who wrote it.
  if (isShown) return 35
  if (words.some((word) => title.includes(word))) return 30
  return FOUND_ELSEWHERE
}

const inState = (row: ItemRow, state: StateFilter) =>
  state === 'all' ||
  row.state.category === state ||
  (state === 'open' && row.state.category === 'draft')

/**
 * The rows at hand that fit, until the services have answered the new
 * question. What a row doesn't say doesn't speak against it.
 */
export function narrowRows(
  rows: readonly ItemRow[],
  {
    state,
    places,
    filters,
    text,
  }: {
    state: StateFilter
    places: readonly Place[]
    filters: ItemFilters
    text: string
  },
): ItemRow[] {
  const is = (person: Person | null | undefined, id: string | undefined) =>
    id === undefined || !person || same(person.id, id) || same(person.name, id)
  return rows.filter((row) => {
    const has = (name: string) =>
      !!row.labels?.some((label) => same(label.name, name))
    const checks = checksState(row.checks)
    return (
      inState(row, state) &&
      (places.length === 0 || places.some((place) => samePlace(place, row))) &&
      is(row.author, filters.author) &&
      (!row.assignees ||
        filters.assignee === undefined ||
        row.assignees.some((person) => is(person, filters.assignee))) &&
      (!row.labels || (filters.labels ?? []).every(has)) &&
      !filters.not_labels?.some(has) &&
      (filters.draft === undefined ||
        (row.state.category === 'draft') === filters.draft) &&
      (!row.review ||
        filters.review === undefined ||
        row.review.state === filters.review) &&
      (checks === null ||
        filters.checks === undefined ||
        checks === filters.checks) &&
      (text === '' || matchScore(row, text) > FOUND_ELSEWHERE)
    )
  })
}

const address = (url: string) =>
  url
    .trim()
    .replace(/[?#].*$/, '')
    .replace(/\/+$/, '')
    .toLowerCase()

export const isAddress = (text: string) => /^https?:\/\/\S+$/i.test(text.trim())

/** The one row an address (also of a page below it) or a `#482` means. */
export function findRow(
  rows: readonly ItemRow[],
  text: string,
): ItemRow | null {
  const wanted = isAddress(text) ? address(text) : text.trim().toLowerCase()
  const found = rows.filter((row) =>
    isAddress(text)
      ? `${wanted}/`.startsWith(`${address(row.url)}/`)
      : row.label.toLowerCase() === wanted,
  )
  return found.length === 1 ? found[0] : null
}
