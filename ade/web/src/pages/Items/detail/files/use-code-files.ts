import {
  useInfiniteQuery,
  useQueries,
  useQueryClient,
} from '@tanstack/react-query'
import { useEffect, useMemo, useState } from 'react'
import { callWorker, problemOf } from '../../api/calls'
import { useItemFiles, useItemThreads } from '../../api/queries'
import type { ChangedFile, FilesAnswer, Problem, Talk } from '../../types'
import { orderDiffFilesForReview } from './file-order'
import { createKeeper } from './keep'

const NO_FILES: ChangedFile[] = []
const NO_THREADS: Talk[] = []
const NO_PROBLEMS: Problem[] = []
const NO_PATHS: string[] = []

/** A file with its patch as it was read, and its tick and count as of now. */
const withNews = (
  file: ChangedFile,
  { viewed, changed_since, open_threads, can }: ChangedFile,
): ChangedFile => ({ ...file, viewed, changed_since, open_threads, can })

/**
 * The files read so far, page by page, and with them the large ones somebody
 * asked for by name. Their patches are read once for a commit; what is said
 * and ticked is read again on its own.
 */
export function useCodeFiles(
  worker: string,
  id: string,
  head: string | undefined,
  /** Only what this one changes. */
  commit: string | undefined,
  visible: boolean,
) {
  const queries = useQueryClient()
  const enabled = visible && head !== undefined
  const all = useItemFiles(worker, id, head, enabled && !commit)
  const single = useInfiniteQuery({
    queryKey: ['items', 'commit', worker, id, head, commit],
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) =>
      callWorker<FilesAnswer>(worker, 'files', {
        id,
        head_sha: head,
        commit,
        patches: true,
        ...(pageParam ? { after: pageParam } : {}),
      }),
    getNextPageParam: (last) => last.next ?? undefined,
    enabled: enabled && !!commit,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  })
  const query = commit ? single : all
  const whole = all.data?.pages[0]
  const news = useItemThreads(worker, id, head, whole, enabled && !commit)
  // The query takes over the first part only after it was drawn once.
  const said = commit ? undefined : (news.data ?? whole)
  const [asked, setAsked] = useState({ head, commit, paths: NO_PATHS })
  const paths =
    asked.head === head && asked.commit === commit ? asked.paths : NO_PATHS
  const large = useQueries({
    queries: paths.map((path) => ({
      queryKey: ['items', 'patch', worker, id, head, commit, path],
      queryFn: () =>
        callWorker<FilesAnswer>(worker, 'files', {
          id,
          head_sha: head,
          ...(commit ? { commit } : {}),
          path,
          patches: true,
        }),
      staleTime: Number.POSITIVE_INFINITY,
      retry: false,
    })),
    combine: (results) =>
      results.map(({ data, error, isFetching }, index) => ({
        path: paths[index],
        file: data?.files.find((file) => file.path === paths[index]),
        failed: error && !isFetching ? problemOf(error).message : null,
        loading: isFetching,
      })),
  })

  const pages = query.data?.pages
  // The viewer draws a file again when it is another object.
  const [keep] = useState(() => createKeeper<ChangedFile>())
  const files = useMemo(() => {
    const seen = new Set<string>()
    const now = new Map(said?.files.map((file) => [file.path, file]))
    // Between two pages a file can shift: the second time it is left out.
    // Each part is ordered by itself: a later one never moves what is read.
    const each = (pages ?? []).flatMap((page) =>
      orderDiffFilesForReview(
        page.files.filter(
          ({ path }) => !seen.has(path) && Boolean(seen.add(path)),
        ),
        ({ path }) => path,
      ),
    )
    return each.length > 0
      ? each.map((file) => {
          const own = now.get(file.path)
          return own
            ? keep(
                file.path,
                [
                  file,
                  own.viewed,
                  own.changed_since,
                  own.open_threads,
                  own.can,
                ],
                () => withNews(file, own),
              )
            : file
        })
      : NO_FILES
  }, [pages, said, keep])

  const problem = query.error ? problemOf(query.error) : null
  const newsProblem = news.error && !commit ? problemOf(news.error) : null
  const moved = [problem, newsProblem].some(
    (one) => one?.code === 'head_moved' || one?.code === 'base_moved',
  )
  useEffect(() => {
    // Then the item says so itself, and offers the newest.
    if (moved)
      void queries.invalidateQueries({
        queryKey: ['items', 'item', worker, id],
      })
  }, [moved, queries, worker, id])
  // It goes into another branch now: the same commit has other patches.
  const isAnother =
    !!news.data?.version &&
    !!whole?.version &&
    news.data.version !== whole.version
  useEffect(() => {
    if (!isAnother) return
    for (const what of ['item', 'files', 'patch'])
      void queries.invalidateQueries({ queryKey: ['items', what, worker, id] })
  }, [isAnother, queries, worker, id])

  return {
    query,
    files,
    problem,
    first: pages?.[0],
    /** The first part of all commits together, also while one is shown. */
    whole,
    /** What is said on the lines, as of now. */
    said: {
      threads: said?.threads ?? NO_THREADS,
      missing: said?.more_threads ?? 0,
      late: (said ?? pages?.[0])?.late,
      problems: said?.problems ?? NO_PROBLEMS,
      failed: newsProblem,
      readAgain: () => void news.refetch(),
    },
    large: new Map(large.map((one) => [one.path, one])),
    load: (path: string) => {
      if (paths.includes(path))
        void queries.invalidateQueries({
          queryKey: ['items', 'patch', worker, id, head, commit, path],
        })
      else setAsked({ head, commit, paths: [...paths, path] })
    },
  }
}
