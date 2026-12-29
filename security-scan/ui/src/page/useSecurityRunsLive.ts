import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { isLiveUpdates, RUN_LIVE_SOURCES, RUNS_HANDLER_ID } from './live-sources.js'
import {
  listRuns,
  type RetryResult,
  RUN_LIST_LIMIT,
  RUN_STATUSES,
  type RunFilters,
  type RunStatus,
  type RunSummary,
  readRun,
  requestRunMode,
  retryRun,
  type SecurityRun,
} from './security-scan-data'
import { isRepositoryScopeCurrent } from './view-state.js'

export type HistoryRow = Omit<RunSummary, 'mode' | 'error'>
const NO_RUNS: HistoryRow[] = []

export function historyRow(run: RunSummary): HistoryRow {
  return {
    run_id: run.run_id,
    repository: run.repository,
    target_sha: run.target_sha,
    resolved_from_head: run.resolved_from_head,
    model: run.model,
    status: run.status,
    attempt: run.attempt,
    finding_count: run.finding_count,
    created_at: run.created_at,
    updated_at: run.updated_at,
    completed_at: run.completed_at,
  }
}

export interface SecurityRunsLive {
  runs: HistoryRow[]
  selectedSummary: RunSummary | null
  totalRuns: number
  statusCounts: Record<RunStatus, number>
  detail: SecurityRun | null
  loading: boolean
  detailLoading: boolean
  refreshing: boolean
  fresh: boolean
  live: boolean
  listError: string | null
  detailError: string | null
  reconciliationRefreshRevision: number
  refresh(): void
  retry(run: RunSummary | SecurityRun): Promise<RetryResult>
  requestSuggestions(run: RunSummary | SecurityRun): Promise<RetryResult>
}

interface RepositoryRunList {
  repositoryKey: string
  runs: HistoryRow[]
}

interface DetailState {
  runId: string | null
  run: SecurityRun | null
  error: string | null
}

export function useSecurityRunsLive(host: Host, filters: RunFilters, selectedId: string | null): SecurityRunsLive {
  const repositoryKey = filters.repository.trim()
  const summaries = useRef(new WeakMap<RepositoryRunList, RunSummary[]>())
  useEffect(() => {
    return () => {
      summaries.current = new WeakMap()
    }
  }, [repositoryKey])
  const {
    data,
    loading: fetching,
    error: listError,
    refresh,
    live: observing,
    fresh,
  } = useWorkerLive<RepositoryRunList>({
    iii: host.iii,
    // Observe the worker's run/reconciliation change functions first, then
    // read once; every call re-reads the list (notify, then query), and a
    // response older than the latest read is dropped by the hook. Without
    // observers the list is re-read on tab focus, never on a timer.
    sources: RUN_LIVE_SOURCES,
    remember: ['security-scan::list', { repository: repositoryKey, limit: RUN_LIST_LIMIT }],
    fetch: async () => {
      const visit = summaries.current
      const rows = await listRuns(host, { repository: repositoryKey, status: '' })
      const history = { repositoryKey, runs: rows.map(historyRow) }
      visit.set(history, rows)
      return history
    },
    handlerId: RUNS_HANDLER_ID,
  })

  const [connectionState, setConnectionState] = useState<unknown>('disconnected')
  useEffect(() => {
    try {
      return host.iii.addConnectionStateListener((state) => {
        setConnectionState(state)
      })
    } catch {
      setConnectionState('disconnected')
    }
  }, [host])

  // The selected run: re-read on selection and whenever the list arrives
  // (change notification, reconnect, tab focus, manual refresh).
  const [detail, setDetail] = useState<DetailState>({ runId: null, run: null, error: null })
  const [detailFetching, setDetailFetching] = useState(false)
  useEffect(() => {
    if (!selectedId) return
    let stale = false
    setDetailFetching(true)
    readRun(host, selectedId)
      .then(
        (run) => {
          if (stale) return
          setDetail({ runId: selectedId, run, error: run ? null : 'This run no longer exists.' })
        },
        (error: unknown) => {
          if (!stale) setDetail({ runId: selectedId, run: null, error: errorMessage(error) })
        },
      )
      .finally(() => {
        if (!stale) setDetailFetching(false)
      })
    return () => {
      stale = true
    }
  }, [data, host, selectedId])

  // Every list arrival is a reconciliation refresh signal.
  const [reconciliationRefreshRevision, setReconciliationRefreshRevision] = useState(0)
  useEffect(() => {
    setReconciliationRefreshRevision((current) => current + 1)
  }, [data])

  const scoped = data && isRepositoryScopeCurrent(repositoryKey, data.repositoryKey) ? data : null
  const allRuns = scoped?.runs ?? NO_RUNS
  const runs = useMemo(
    () => (filters.status ? allRuns.filter((run) => run.status === filters.status) : allRuns),
    [allRuns, filters.status],
  )
  const statusCounts = useMemo(() => {
    const counts = Object.fromEntries(RUN_STATUSES.map((status) => [status, 0])) as Record<RunStatus, number>
    for (const run of allRuns) counts[run.status] += 1
    return counts
  }, [allRuns])
  const detailIsCurrent = detail.runId === selectedId
  const currentDetail =
    detailIsCurrent && detail.run && (!repositoryKey || detail.run.repository === repositoryKey) ? detail.run : null

  const retry = useCallback(
    async (run: RunSummary | SecurityRun) => {
      const result = await retryRun(host, run)
      refresh()
      return result
    },
    [host, refresh],
  )

  const requestSuggestions = useCallback(
    async (run: RunSummary | SecurityRun) => {
      const result = await requestRunMode(host, run, 'suggest')
      refresh()
      return result
    },
    [host, refresh],
  )

  return {
    runs,
    selectedSummary:
      fresh && scoped ? (summaries.current.get(scoped)?.find((row) => row.run_id === selectedId) ?? null) : null,
    totalRuns: allRuns.length,
    statusCounts,
    detail: currentDetail,
    loading: !scoped && !listError,
    detailLoading: selectedId !== null && (detailFetching || !detailIsCurrent),
    refreshing: fetching && scoped !== null,
    fresh,
    live: isLiveUpdates(observing, connectionState),
    listError,
    detailError: detailIsCurrent ? detail.error : null,
    reconciliationRefreshRevision,
    refresh,
    retry,
    requestSuggestions,
  }
}
