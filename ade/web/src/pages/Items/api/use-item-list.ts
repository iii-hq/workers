import {
  type QueryKey,
  useQueries,
  useQuery,
  useQueryClient,
} from '@tanstack/react-query'
import { useEffect, useMemo, useRef, useState } from 'react'
import type { ListRequest } from '../types'
import { reading } from './fresh'
import { dropLastList, keepLastList, readLastList } from './last-list'
import { type ListPage, mergeLists } from './merge-lists'
import type { Asked } from './places'
import { type SourcesAnswer, sourcesKey } from './queries'
import {
  type Cursors,
  cursorsAfter,
  idsOf,
  isRefused,
  isUnread,
  readPage,
} from './read-list'

/** As many as a worker gives at once: 500 rows are five questions. */
const LIMIT = 100
const START: Cursors = {}
const NO_PAGES: Cursors[] = []
const NOBODY: string[] = []

type Request = Omit<ListRequest, 'cursor' | 'fresh' | 'limit' | 'places'>

/** The page can narrow the rows of one to the other while it waits. */
function isNear(
  list: unknown,
  { mine, sources, view }: Request,
  asked: readonly Asked[],
): boolean {
  if (typeof list !== 'string') return false
  const [before, askedBefore]: [Request, Asked[]] = JSON.parse(list)
  const workers = (of: readonly Asked[]) =>
    of.map(({ worker }) => worker).join()
  return (
    before.mine === mine &&
    before.view === view &&
    before.sources?.join('\n') === sources?.join('\n') &&
    // A source has its id from its worker: another one can have the same.
    (!sources || workers(askedBefore) === workers(asked))
  )
}

/**
 * One list over all workers. Only its first page is asked for again by itself,
 * no sooner than the workers say and never while nobody sees it; by the clock
 * only for those that don't tell when it changed (`told`). The pages
 * after it are read again when the first one has other rows than before.
 */
export function useItemList(
  request: Request,
  asked: readonly Asked[],
  visible: boolean,
  told: readonly string[] = NOBODY,
) {
  const queries = useQueryClient()
  const enabled = visible && asked.length > 0
  const list = JSON.stringify([request, asked])
  const [more, setMore] = useState({ list, pages: NO_PAGES })
  const later = more.list === list ? more.pages : NO_PAGES

  const page = (cursors: Cursors) => {
    const queryKey: QueryKey = ['items', 'list', list, cursors]
    return {
      queryKey,
      queryFn: () =>
        reading(queryKey, (how) =>
          readPage({
            request: { ...request, limit: LIMIT, ...how },
            asked,
            cursors,
            before: queries.getQueryData<ListPage>(queryKey),
            sourceOf: (worker, id) =>
              queries
                .getQueryData<SourcesAnswer>(sourcesKey(worker))
                ?.sources.find((source) => source.id === id),
          }),
        ),
      enabled,
      retry: false,
    }
  }
  const { kind } = request
  const last = useMemo(() => readLastList(kind, list), [kind, list])
  const first = useQuery({
    ...page(START),
    initialData: last?.page,
    // Never taken for new: it is read again at once.
    initialDataUpdatedAt: 0,
    // Where nobody is asked, the last answer isn't one to wait with.
    // Nor are rows of another service or of other people.
    placeholderData: (before: ListPage | undefined, query) =>
      asked.length > 0 && isNear(query?.queryKey[2], request, asked)
        ? before
        : undefined,
    refetchInterval: ({ state }) => {
      // Of a failure nobody tells.
      const parts = (state.data?.parts ?? []).filter(
        ({ worker, answer }) =>
          !told.includes(worker) ||
          !answer ||
          (answer.items.length === 0 && answer.problems.length > 0),
      )
      return visible && parts.length > 0
        ? mergeLists([{ parts }]).refreshAfterMs
        : false
    },
    refetchOnWindowFocus: true,
    staleTime: 15_000,
  })
  const rest = useQueries({
    queries: later.map((cursors) => ({
      ...page(cursors),
      staleTime: Number.POSITIVE_INFINITY,
    })),
    // `read` stays the same array as long as no page has changed.
    combine: (results) => ({
      read: results.flatMap(({ data }) => (data ? [data] : [])),
      lastPage: results.at(-1),
    }),
  })

  // A row that came or went moves the borders between the pages.
  const rows = first.isPlaceholderData
    ? null
    : idsOf(first.data).sort().join('\n')
  const seen = useRef({ list, rows })
  useEffect(() => {
    const before = seen.current
    seen.current = { list, rows }
    if (before.list !== list || before.rows === null || before.rows === rows)
      return
    void queries.invalidateQueries(
      {
        queryKey: ['items', 'list', list],
        predicate: ({ queryKey }) =>
          Object.keys(queryKey[3] as Cursors).length > 0,
      },
      // After a gap they are being read beside the first one.
      { cancelRefetch: false },
    )
  }, [list, rows, queries])

  // Only what a service has answered: not the rows kept over a failure.
  const { dataUpdatedAt } = first
  const fresh =
    first.isPlaceholderData || dataUpdatedAt === 0 ? undefined : first.data
  useEffect(() => {
    if (fresh?.parts.length && fresh.parts.every(({ failed }) => !failed))
      keepLastList(kind, list, fresh)
    else if (fresh?.parts.some(({ failed }) => failed?.some(isRefused)))
      dropLastList(kind)
  }, [fresh, kind, list])

  const { read, lastPage } = rest
  const pages = useMemo(
    () => (first.data ? [first.data, ...read] : read),
    [first.data, read],
  )
  const merged = useMemo(() => mergeLists(pages), [pages])

  const lastFailed = !!lastPage && isUnread(lastPage.data)
  const next =
    first.data && !first.isPlaceholderData && !lastPage?.isPending
      ? cursorsAfter(lastPage?.data ?? first.data, asked, later.at(-1) ?? START)
      : undefined
  // Something couldn't be read there, so it goes on from the same place: that
  // page once more, not another one behind it.
  const isAgain =
    !!next && JSON.stringify(next) === JSON.stringify(later.at(-1))
  return {
    ...merged,
    pages,
    isPending: asked.length > 0 && first.isPending,
    isPlaceholderData: first.isPlaceholderData,
    refetch: first.refetch,
    isLoadingMore:
      !!lastPage &&
      (lastPage.isPending || ((lastFailed || isAgain) && lastPage.isFetching)),
    /** "Load more" failed; what is here stays. */
    moreFailed: lastFailed && !lastPage.isFetching,
    hasMore: lastFailed || !!lastPage?.isPending || next !== undefined,
    loadMore: () => {
      if (lastPage && (lastFailed || isAgain)) void lastPage.refetch()
      else if (next) setMore({ list, pages: [...later, next] })
    },
  }
}
