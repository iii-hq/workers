import { formatDateTime } from '@iii-dev/console-ui/format'
import { type ListPage, type MergedList, problemKey } from '../api/merge-lists'
import type { Place } from '../api/places'
import type { WorkerSource } from '../api/queries'
import type { ItemKind, Problem } from '../types'

type WorkerProblem = Problem & { worker: string }

/** One thing that couldn't be read, ready to be shown. */
export interface ProblemLine {
  key: string
  /** Service, place and account, as far as they are known. */
  where: string[]
  text: string
  signInUrl?: string
}

const and = new Intl.ListFormat('en', { type: 'conjunction' })
const or = new Intl.ListFormat('en', { type: 'disjunction' })

/** The service's name, with its host where two of them share the name. */
export function sourceName(
  source: WorkerSource,
  sources: readonly WorkerSource[],
): string {
  const twins = sources.filter(({ name }) => name === source.name)
  if (new Set(twins.map(({ host }) => host)).size > 1)
    return `${source.name} (${source.host})`
  return twins.length > 1 && source.account
    ? `${source.name} (${source.account})`
    : source.name
}

function serviceOf(
  worker: string,
  sources: readonly WorkerSource[],
  id?: string | null,
): string {
  const its = sources.filter((source) => source.worker === worker)
  const one = its.find((source) => source.id === id)
  if (one) return sourceName(one, sources)
  return its.length > 0
    ? and.format([...new Set(its.map(({ name }) => name))])
    : worker
}

/** `14:20`, with its day when that isn't today. */
export function clockTime(at: string, now: number): string {
  const day = (time: number) => new Date(time).toDateString()
  return formatDateTime(at, {
    date:
      day(Date.parse(at)) === day(now)
        ? false
        : { day: 'numeric', month: 'short' },
    time: { hour: '2-digit', minute: '2-digit' },
  })
}

/**
 * Everything that stands above the list: what the accounts say of themselves,
 * what this reading ran into, and since when a service's rows are old.
 */
export function problemLines(
  sources: readonly WorkerSource[],
  { problems, late }: Pick<MergedList, 'problems' | 'late'>,
  now: number,
): ProblemLine[] {
  const lines = new Map<string, ProblemLine>()
  const add = (problem: WorkerProblem, since?: string) => {
    const { worker, code, source, place, account } = problem
    const key = problemKey(problem)
    const service = serviceOf(worker, sources, source)
    const until =
      problem.retry_at && Date.parse(problem.retry_at) > now
        ? ` until ${clockTime(problem.retry_at, now)}`
        : ' for now'
    const said =
      code === 'rate_limited'
        ? `${service} allows no more${until}.`
        : problem.message
    lines.set(key, {
      key,
      where: [service, place, account].filter((part) => !!part) as string[],
      text: since
        ? `${said} Its rows are from ${clockTime(since, now)}.`
        : said,
      ...(problem.sign_in_url ? { signInUrl: problem.sign_in_url } : {}),
    })
  }
  for (const source of sources)
    if (source.problem)
      add({
        account: source.account,
        ...source.problem,
        source: source.id,
        worker: source.worker,
      })
  for (const problem of problems) {
    // A worker that has no such items at all is no trouble to anybody.
    const none = !sources.some(({ worker }) => worker === problem.worker)
    if (problem.code === 'unsupported' && none && sources.length > 0) continue
    add(problem)
  }
  for (const { worker, since, problem } of late)
    add({ ...problem, worker }, since)
  return [...lines.values()]
}

const FILTERS: Record<string, string> = {
  author: 'author',
  assignee: 'assignee',
  reviewer: 'reviewer',
  labels: 'label',
  not_labels: 'label it must not have',
  draft: 'draft',
  review: 'review',
  checks: 'checks',
  mine: 'what is mine',
  places: 'place',
  state: 'state',
  search: 'words',
}

/** Whose rows are left out, because it can't filter by what was asked. */
export const unsupportedLines = (
  unsupported: MergedList['unsupported'],
  sources: readonly WorkerSource[],
) =>
  unsupported.map(({ worker, filters }) => {
    const names = or.format(filters.map((name) => FILTERS[name] ?? name))
    // Another service of the same worker may be able to.
    const its = sources.filter(
      (source) =>
        source.worker === worker &&
        filters.some((name) => !source.filters.includes(name)),
    )
    return `${serviceOf(worker, its)} can’t filter by ${names}, so its rows are left out.`
  })

/** With its host where another one of them has the same name. */
export const placeName = (place: Place, all: readonly Place[]) =>
  all.some(
    ({ host, scope }) =>
      scope.toLowerCase() === place.scope.toLowerCase() && host !== place.host,
  )
    ? `${place.scope} (${place.host})`
    : place.scope

const NOUNS: Record<ItemKind, string> = {
  pull_request: 'pull requests',
  issue: 'issues',
}
export const nounOf = (kind: ItemKind) => NOUNS[kind]

/** Why there is no row. An error never looks like an empty list. */
export type EmptyReason = 'unread' | 'partly' | 'no_match' | 'nothing_open'

export function emptyReason(
  pages: readonly ListPage[],
  problems: number,
  narrowed: boolean,
): EmptyReason {
  const clean = pages
    .flatMap(({ parts }) => parts)
    .some(({ answer }) => answer && !answer.late && !answer.problems.length)
  if (problems > 0) return clean ? 'partly' : 'unread'
  return narrowed ? 'no_match' : 'nothing_open'
}
