import type { Item, ListAnswer, ListRequest, Problem, Source } from '../types'
import { callWorker, problemOf } from './calls'
import { type ListPage, rowKey, type WorkerPage } from './merge-lists'
import type { Asked } from './places'

/**
 * Where each worker goes on; `null` when it has no more, and `''` for one that
 * has to be asked from its start: it couldn't be read so far.
 */
export type Cursors = Record<string, string | null>

const sameWord = (a: string, b: string) => a.toLowerCase() === b.toLowerCase()

type SourceOf = (worker: string, id: string) => Source | undefined

/** The service won't show it to this account any more. */
const REFUSED = new Set<Problem['code']>([
  'forbidden',
  'missing_scope',
  'not_signed_in',
  'saml',
])
export const isRefused = ({ code }: Problem) => REFUSED.has(code)

/** Whether a row couldn't be read because of a problem, and may stay. */
function isAbout(
  problem: Problem,
  item: Item,
  find: (id: string) => Source | undefined,
): boolean {
  const { code, place, account } = problem
  // The service has said all it says: what isn't there may be gone.
  if (code === 'unsupported' || code === 'invalid') return false
  if (isRefused(problem)) return false
  const source = problem.source ? find(problem.source) : undefined
  if (source && !sameWord(source.host, item.host)) return false
  if (
    place &&
    !sameWord(item.scope, place) &&
    !sameWord(`${item.host}/${item.scope}`, place)
  )
    return false
  const whose = account ?? source?.account
  if (whose && item.account) return sameWord(whose, item.account)
  // Not known whose it is: rather shown as old than gone.
  return true
}

/**
 * An answer with problems, and the rows it had before of what couldn't be
 * read this time: they aren't gone, only unread.
 */
function withKept(
  worker: string,
  answer: ListAnswer,
  kept: ListAnswer | undefined,
  sourceOf: SourceOf,
): WorkerPage {
  const { items, problems } = answer
  if (!kept || problems.length === 0) return { worker, answer }
  const known = new Set(items.map(rowKey))
  const unread = kept.items.filter(
    (item) =>
      !known.has(rowKey(item)) &&
      problems.some((problem) =>
        isAbout(problem, item, (id) => sourceOf(worker, id)),
      ),
  )
  if (unread.length === 0) return { worker, answer }
  // Nothing but problems: what was there is still the better news.
  if (items.length === 0)
    return { worker, failed: problems, kept: { ...kept, items: unread } }
  return {
    worker,
    answer: {
      ...answer,
      items: [...items, ...unread],
      late: answer.late ?? {
        since: kept.late?.since ?? kept.read_at,
        problem: problems[0],
      },
    },
  }
}

/** One page of the list from every worker that has more. */
export async function readPage({
  request,
  asked,
  cursors,
  before,
  sourceOf,
}: {
  request: Omit<ListRequest, 'places'>
  asked: readonly Asked[]
  cursors: Cursors
  /** The same page as it was read last. */
  before: ListPage | undefined
  sourceOf: SourceOf
}): Promise<ListPage> {
  const parts = await Promise.all(
    asked
      .filter(({ worker }) => cursors[worker] !== null)
      .map(async ({ worker, places }): Promise<WorkerPage> => {
        const cursor = cursors[worker]
        const had = before?.parts.find((part) => part.worker === worker)
        const kept = had?.answer ?? had?.kept
        try {
          const answer = await callWorker<ListAnswer>(worker, 'list', {
            ...request,
            ...(places ? { places } : {}),
            ...(cursor ? { cursor } : {}),
          })
          return withKept(worker, answer, kept, sourceOf)
        } catch (error) {
          const problem = problemOf(error)
          return {
            worker,
            failed: [problem],
            ...(isRefused(problem) ? {} : { kept }),
          }
        }
      }),
  )
  return { parts }
}

/** The place after a page, or nothing when every worker is through. */
export function cursorsAfter(
  page: ListPage,
  asked: readonly Asked[],
  /** Where this page itself began. */
  from: Cursors,
): Cursors | undefined {
  const next: Cursors = Object.fromEntries(
    asked.map(({ worker }) => {
      const part = page.parts.find((one) => one.worker === worker)
      const read = part?.answer ?? part?.kept
      return [
        worker,
        part && !read ? (from[worker] ?? '') : (read?.next ?? null),
      ]
    }),
  )
  return Object.values(next).some(Boolean) ? next : undefined
}

/** A worker failed there, and has nothing older to show. */
export const isUnread = (page: ListPage | undefined) =>
  !!page?.parts.some(({ failed, kept }) => failed && !kept)

export const idsOf = (page: ListPage | undefined): string[] =>
  (page?.parts ?? []).flatMap(({ answer, kept }) =>
    ((answer ?? kept)?.items ?? []).map(({ id }) => id),
  )
