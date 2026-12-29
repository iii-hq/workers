import { useQuery } from '@tanstack/react-query'
import { useEffect, useRef } from 'react'
import type { ReportAnswer, ReportCard, ReportsAnswer } from '../types'
import { callWorker, problemOf } from './calls'
import { reading } from './fresh'

const FRESH_MS = 60_000

/**
 * The reports attached to a pull request, where its service has such a thing.
 * No event tells of them: they are read again with a new commit, and when
 * somebody comes back after a while.
 */
export function useReports(
  worker: string,
  id: string,
  headSha: string | undefined,
  enabled: boolean,
): { reports: ReportCard[]; trouble: string | null } {
  const queryKey = ['items', 'reports', worker, id]
  const { data, error, refetch } = useQuery({
    queryKey,
    queryFn: () =>
      reading(queryKey, (how) =>
        callWorker<ReportsAnswer>(worker, 'reports', { id, ...how }),
      ),
    enabled,
    staleTime: FRESH_MS,
    refetchOnWindowFocus: true,
    retry: false,
  })
  // What was there stays until the answer for the new commit is.
  const seen = useRef({ id, headSha })
  useEffect(() => {
    const before = seen.current
    seen.current = { id, headSha }
    if (enabled && before.id === id && before.headSha !== headSha)
      void refetch()
  }, [enabled, id, headSha, refetch])
  // Where the service has no such thing for this one, that is no trouble.
  if (data && !data.available) return { reports: [], trouble: null }
  const reports = data?.reports ?? []
  const old = data && error ? problemOf(error) : data?.late?.problem
  const missing = data ? data.problems[0] : error && problemOf(error)
  const trouble = old
    ? `This may be old: ${old.message}`
    : missing
      ? `${reports.length > 0 ? 'Not all of them' : 'They'} couldn’t be read: ${missing.message}`
      : null
  return { reports, trouble }
}

/** One of them with its text, as of its last change. */
export function useReport(
  worker: string,
  id: string,
  { report, updated_at }: ReportCard,
  enabled: boolean,
) {
  return useQuery({
    queryKey: ['items', 'report', worker, id, report, updated_at],
    queryFn: () => callWorker<ReportAnswer>(worker, 'report', { id, report }),
    enabled,
    // The service was away and this is what its worker still had: it is asked
    // for again the next time somebody looks.
    staleTime: ({ state }) => (state.data?.late ? 0 : Number.POSITIVE_INFINITY),
    retry: false,
  })
}
