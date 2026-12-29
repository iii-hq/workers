import {
  Button,
  EmptyState,
  Eyebrow,
  type Host,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  SearchField,
  Select,
  Skeleton,
  LiveBadge,
  StatusDot,
  StatusPanel,
  uiClasses,
} from '@iii-dev/console-ui'
import { errorMessage, formatRelative } from '@iii-dev/console-ui/format'
import { useContainerNarrow } from '@iii-dev/console-ui/hooks'
import { MessageSquare, RefreshCw, ShieldCheck, TriangleAlert } from '@iii-workers/icons'
import { Activity, useEffect, useMemo, useRef, useState } from 'react'
import { ScanRequestForm } from './ScanRequestForm'
import { buildStatusOptions } from './security-dashboard.js'
import { SecurityRunDetail } from './SecurityRunDetail'
import {
  formatStatus,
  formatTimestamp,
  ensureAnalysisConversation,
  isTerminal,
  listAnalysisConversations,
  openAnalysisConversation,
  RUN_STATUSES,
  type RunFilters,
  type RunStatus,
  cancelRun,
  canCancelRun,
  commitScopeLabel,
} from './security-scan-data'
import { useFollowAnalysisChat } from './useFollowAnalysisChat'
import { useSecurityActions } from './useSecurityActions'
import { useSecurityReconciliation } from './useSecurityReconciliation'
import { type HistoryRow, useSecurityRunsLive } from './useSecurityRunsLive'
import { automaticFocusTarget, beginRetry, scanHistoryDescription, settleRetry } from './view-state.js'

const NARROW_BELOW = 760
type RetryStates = Record<string, { pending: boolean; error: string | null }>
type FocusTarget = { kind: 'run'; runId: string } | { kind: 'filter' }
// Console Select reserves the empty string for its placeholder state.
type StatusOptionValue = RunStatus | 'all'
type SuggestionState = {
  runId: string
  pending: boolean
  error: string | null
  message: string | null
}

function statusTone(status: RunStatus): 'accent' | 'alert' | 'warn' | 'ink' {
  if (status === 'failed') return 'alert'
  if (status === 'cancelling') return 'warn'
  if (status === 'completed') return 'accent'
  return status === 'cancelled' ? 'ink' : 'accent'
}

function findingLabel(count: number): string {
  return `${count} ${count === 1 ? 'finding' : 'findings'}`
}

function ago(timestamp: number): string {
  const relative = formatRelative(timestamp)
  return relative === 'just now' ? relative : `${relative} ago`
}

function RunListRow({
  run,
  selected,
  fresh,
  cancelling,
  analysisSessionId,
  onSelect,
  onCancel,
  onOpenChat,
  buttonRef,
}: {
  run: HistoryRow
  selected: boolean
  fresh: boolean
  cancelling: boolean
  analysisSessionId?: string
  onSelect(): void
  onCancel(): void
  onOpenChat(): void
  buttonRef(node: HTMLButtonElement | null): void
}) {
  const stoppable = canCancelRun(run.status)
  return (
    <li className="security-scan-ui-run-item">
      <button
        type="button"
        className="security-scan-ui-run"
        data-selected={selected ? 'true' : undefined}
        aria-current={selected ? 'true' : undefined}
        aria-label={`${run.repository} ${commitScopeLabel(run)}, ${formatStatus(run.status)}, ${findingLabel(run.finding_count)}`}
        data-run-id={run.run_id}
        ref={buttonRef}
        onClick={onSelect}
      >
        <span className="security-scan-ui-run-topline">
          <span className="security-scan-ui-run-repo" title={run.repository}>
            {run.repository}
          </span>
          <StatusDot tone={statusTone(run.status)} pulse={!isTerminal(run.status)} title={formatStatus(run.status)} />
        </span>
        <span className="security-scan-ui-run-context">
          <code>{commitScopeLabel(run)}</code>
          {run.model ? (
            <>
              <span aria-hidden="true">·</span>
              <span title={run.model}>{run.model}</span>
            </>
          ) : null}
        </span>
        <span className="security-scan-ui-run-meta">
          <span title={formatTimestamp(run.updated_at)}>{ago(run.updated_at)}</span>
          <span className="security-scan-ui-run-result">
            <span className="security-scan-ui-run-status">{formatStatus(run.status)}</span>
            <span className="security-scan-ui-run-count">{findingLabel(run.finding_count)}</span>
          </span>
        </span>
      </button>
      {analysisSessionId || stoppable || run.status === 'cancelling' ? (
        <div className="security-scan-ui-run-actions">
          {analysisSessionId ? (
            <Button
              variant="ghost"
              size="sm"
              className="security-scan-ui-run-chat"
              aria-label={`Open ${run.repository} analysis chat`}
              title="Open analysis chat"
              onClick={(event) => {
                event.preventDefault()
                event.stopPropagation()
                onOpenChat()
              }}
            >
              <MessageSquare size={16} />
            </Button>
          ) : null}
          {stoppable || run.status === 'cancelling' ? (
            <Button
              variant="ghost"
              size="sm"
              disabled={!fresh || cancelling || run.status === 'cancelling'}
              aria-label={`Stop ${run.repository} scan`}
              onClick={(event) => {
                event.preventDefault()
                event.stopPropagation()
                onCancel()
              }}
            >
              {cancelling || run.status === 'cancelling' ? 'stopping' : 'stop'}
            </Button>
          ) : null}
        </div>
      ) : null}
    </li>
  )
}

export function SecurityScanPage({
  host,
  panelSide = 'left',
  onRequestClose,
  conversationId,
}: { host: Host } & Partial<PageRenderProps>) {
  const [filters, setFilters] = useState<RunFilters>({
    repository: '',
    status: '',
  })
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [narrowDetailOpen, setNarrowDetailOpen] = useState(false)
  const [retryStates, setRetryStates] = useState<RetryStates>({})
  const [suggestionState, setSuggestionState] = useState<SuggestionState | null>(null)
  const [pendingSuggestionRunId, setPendingSuggestionRunId] = useState<string | null>(null)
  const [pendingNewRunId, setPendingNewRunId] = useState<string | null>(null)
  const [followRunId, setFollowRunId] = useState<string | null>(null)
  const [followStartConversationId, setFollowStartConversationId] = useState<string | null>(null)
  const [cancelStates, setCancelStates] = useState<RetryStates>({})
  const [analysisSessionIds, setAnalysisSessionIds] = useState<Record<string, string>>({})
  const { ref: shellRef, narrow } = useContainerNarrow({ below: NARROW_BELOW })
  const detailBackRef = useRef<HTMLButtonElement | null>(null)
  const repositoryFilterRef = useRef<HTMLInputElement | null>(null)
  const runButtonRefs = useRef(new Map<string, HTMLButtonElement>())
  const restoreFocusTargetRef = useRef<FocusTarget | null>(null)

  const {
    runs,
    selectedSummary,
    totalRuns,
    statusCounts,
    detail,
    loading,
    detailLoading,
    refreshing,
    fresh,
    live,
    listError,
    detailError,
    reconciliationRefreshRevision,
    refresh,
    retry,
    requestSuggestions,
  } = useSecurityRunsLive(host, filters, selectedId)
  const selected = useMemo(() => runs.find((run) => run.run_id === selectedId) ?? null, [runs, selectedId])
  const selectedStatus = selected?.status
  // Reconciliation can start a GitHub collection, even on an automatic read.
  const reconciliation = useSecurityReconciliation(
    host,
    fresh && selected ? selectedId : null,
    reconciliationRefreshRevision,
  )
  const actions = useSecurityActions(host, fresh && (!detail || !selected || detail.updated_at >= selected.updated_at))
  useFollowAnalysisChat(host, fresh ? followRunId : null, followStartConversationId, conversationId, () =>
    setFollowRunId(null),
  )

  const statusOptions = useMemo(
    () =>
      buildStatusOptions(RUN_STATUSES, statusCounts, totalRuns) as Array<{
        value: StatusOptionValue
        label: string
      }>,
    [statusCounts, totalRuns],
  )

  const runIdsSignature = useMemo(
    () =>
      runs
        .map((run) => run.run_id)
        .sort()
        .join('\u0001'),
    [runs],
  )

  const beginFollow = (runId: string) => {
    setFollowStartConversationId(conversationId?.trim() || null)
    setFollowRunId(runId)
  }

  useEffect(() => {
    if (!fresh || !followRunId) return
    const followed = runs.find((run) => run.run_id === followRunId)
    if (!followed) return
    if (followed.status === 'failed' || followed.status === 'cancelled') {
      setFollowRunId(null)
    }
  }, [followRunId, fresh, runs])

  useEffect(() => {
    let cancelled = false
    void listAnalysisConversations(host)
      .then((sessions) => {
        if (cancelled) return
        setAnalysisSessionIds(Object.fromEntries(sessions.map((session) => [session.runId, session.sessionId])))
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [host, runIdsSignature])

  useEffect(() => {
    if (!fresh || !selectedStatus || !selectedId || analysisSessionIds[selectedId]) return
    let cancelled = false
    void ensureAnalysisConversation(host, selectedId)
      .then((sessionId) => {
        if (cancelled || !sessionId) return
        setAnalysisSessionIds((current) => ({ ...current, [selectedId]: sessionId }))
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [analysisSessionIds, fresh, host, selectedId, selectedStatus])

  useEffect(() => {
    const pendingId = pendingNewRunId ?? pendingSuggestionRunId
    if (!fresh || !pendingId) return
    if (!runs.some((run) => run.run_id === pendingId)) return
    setSelectedId(pendingId)
    setPendingNewRunId(null)
    setPendingSuggestionRunId(null)
    if (narrow) setNarrowDetailOpen(true)
  }, [fresh, narrow, pendingNewRunId, pendingSuggestionRunId, runs])

  useEffect(() => {
    if (!fresh) return
    if (runs.length === 0) {
      if (pendingNewRunId || pendingSuggestionRunId) return
      const focusTarget = automaticFocusTarget(narrow, narrowDetailOpen, null)
      if (focusTarget) restoreFocusTargetRef.current = focusTarget
      setSelectedId(null)
      setNarrowDetailOpen(false)
      return
    }
    if (!selectedId || !runs.some((run) => run.run_id === selectedId)) {
      const nextRunId = runs[0].run_id
      const focusTarget = automaticFocusTarget(narrow, narrowDetailOpen, nextRunId)
      if (focusTarget) restoreFocusTargetRef.current = focusTarget
      setSelectedId(nextRunId)
      setNarrowDetailOpen(false)
    }
  }, [fresh, narrow, narrowDetailOpen, pendingNewRunId, pendingSuggestionRunId, runs, selectedId])

  useEffect(() => {
    if (!narrow) return
    const frame = window.requestAnimationFrame(() => {
      if (narrowDetailOpen) {
        detailBackRef.current?.focus()
        return
      }
      const target = restoreFocusTargetRef.current
      if (!target) return
      if (target.kind === 'run') {
        const row = runButtonRefs.current.get(target.runId)
        if (row) row.focus()
        else repositoryFilterRef.current?.focus()
      } else {
        repositoryFilterRef.current?.focus()
      }
      restoreFocusTargetRef.current = null
    })
    return () => window.cancelAnimationFrame(frame)
  }, [narrow, narrowDetailOpen])

  const selectRun = (runId: string) => {
    setSelectedId(runId)
    if (narrow) setNarrowDetailOpen(true)
  }

  const performRetry = async () => {
    if (!selected) return
    const runId = selected.run_id
    const retryTarget = selectedSummary ?? detail
    if (!fresh || !retryTarget) return
    setRetryStates((current) => beginRetry(current, runId))
    let retryError: string | null = null
    try {
      const result = await retry(retryTarget)
      beginFollow(result.run_id)
      setPendingNewRunId(result.run_id)
      if (result.deduplicated && result.status === 'failed') {
        retryError = 'Cleanup is still pending. Retry again shortly.'
      }
    } catch (error) {
      retryError = errorMessage(error)
    } finally {
      setRetryStates((current) => settleRetry(current, runId, retryError))
    }
  }

  const performCancel = async (runId: string) => {
    setCancelStates((current) => beginRetry(current, runId))
    let cancelError: string | null = null
    try {
      await cancelRun(host, runId)
      refresh()
      if (followRunId === runId) setFollowRunId(null)
    } catch (error) {
      cancelError = errorMessage(error)
    } finally {
      setCancelStates((current) => settleRetry(current, runId, cancelError))
    }
  }

  const openAnalysisChat = (runId: string) => {
    const sessionId = analysisSessionIds[runId]
    if (sessionId) openAnalysisConversation(host, sessionId)
  }

  const performSuggestionRequest = async () => {
    if (!selected) return
    const runId = selected.run_id
    const requestTarget = detail?.run_id === runId ? detail : selectedSummary
    if (!fresh || !requestTarget) return
    setSuggestionState({ runId, pending: true, error: null, message: null })
    try {
      const result = await requestSuggestions(requestTarget)
      setFilters((current) => ({ ...current, status: '' }))
      setPendingSuggestionRunId(result.run_id)
      beginFollow(result.run_id)
      setSuggestionState({
        runId,
        pending: false,
        error: null,
        message: result.deduplicated
          ? `Opening the existing ${formatStatus(result.status)} suggestion run.`
          : `Suggestion run ${formatStatus(result.status)}. Opening it when it appears in history.`,
      })
    } catch (error) {
      setSuggestionState({
        runId,
        pending: false,
        error: errorMessage(error),
        message: null,
      })
    }
  }

  const leaveNarrowDetail = () => {
    if (selectedId) restoreFocusTargetRef.current = { kind: 'run', runId: selectedId }
    setNarrowDetailOpen(false)
  }

  const showDetail = narrowDetailOpen && selected !== null
  const showSidebar = !narrow || !showDetail
  const showMain = !narrow || showDetail
  const filtersActive = Boolean(filters.repository.trim() || filters.status)

  return (
    <PageShell ref={shellRef} className="security-scan-ui-shell" data-narrow={narrow ? 'true' : undefined}>
      <PageHeader
        icon={<ShieldCheck />}
        title="security scans"
        description={
          loading ? (narrow ? 'loading' : 'loading review history') : scanHistoryDescription(totalRuns, narrow)
        }
        actions={
          <>
            {!fresh && !loading && !listError ? <span>Updating…</span> : null}
            <LiveBadge
              live={live}
              label={live ? undefined : 'Offline'}
              title={
                live
                  ? 'Run updates arrive through security-scan change notifications.'
                  : 'Live updates are unavailable. Runs refresh on reconnect, on tab focus, and on refresh.'
              }
            />
            <Button
              variant="ghost"
              size="sm"
              className="security-scan-ui-refresh"
              aria-label="Refresh security scans"
              title="Refresh security scans"
              onClick={refresh}
              disabled={loading}
            >
              <RefreshCw size={16} className={refreshing ? uiClasses.spin : undefined} />
              <span>refresh</span>
            </Button>
          </>
        }
        onClose={onRequestClose}
      />

      <PageBody side={panelSide} className="security-scan-ui-body">
        <Activity mode={showSidebar ? 'visible' : 'hidden'}>
          <PageSidebar width={320} className="security-scan-ui-sidebar">
            <div className="security-scan-ui-history-head">
              <div>
                <Eyebrow>history</Eyebrow>
                <strong>Scan runs</strong>
              </div>
              <span aria-live="polite">{runs.length === totalRuns ? totalRuns : `${runs.length} of ${totalRuns}`}</span>
            </div>
            <ScanRequestForm
              host={host}
              conversationId={conversationId}
              onStarted={(runId) => {
                setFilters({ repository: '', status: '' })
                setPendingNewRunId(runId)
                beginFollow(runId)
                refresh()
              }}
            />
            <div className="security-scan-ui-filters">
              <div className="security-scan-ui-filter-head">
                <Eyebrow>filter history</Eyebrow>
                {filtersActive ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      setFilters({ repository: '', status: '' })
                      setNarrowDetailOpen(false)
                    }}
                  >
                    clear
                  </Button>
                ) : null}
              </div>
              <div className="security-scan-ui-filter">
                <label htmlFor="security-scan-repository-filter" className={uiClasses.eyebrow}>
                  repository
                </label>
                <SearchField
                  ref={repositoryFilterRef}
                  id="security-scan-repository-filter"
                  value={filters.repository}
                  onChange={(repository) => {
                    setFilters((current) => ({ ...current, repository }))
                    setNarrowDetailOpen(false)
                  }}
                  placeholder="all repository IDs"
                  aria-label="repository"
                  spellCheck={false}
                />
              </div>
              <div className="security-scan-ui-filter">
                <span id="security-scan-status-label" className={uiClasses.eyebrow}>
                  status
                </span>
                <Select
                  value={filters.status || 'all'}
                  options={statusOptions}
                  onChange={(status) => {
                    setFilters((current) => ({
                      ...current,
                      status: status === 'all' ? '' : status,
                    }))
                    setNarrowDetailOpen(false)
                  }}
                  aria-label="Filter runs by status"
                />
              </div>
            </div>

            <div className="security-scan-ui-run-scroll">
              {listError ? (
                <StatusPanel
                  variant="alert"
                  role="alert"
                  icon={<TriangleAlert size={16} />}
                  headline="failed to load runs"
                  detail={listError}
                  action={
                    <Button variant="ghost" size="sm" onClick={refresh}>
                      retry
                    </Button>
                  }
                />
              ) : null}
              {listError && runs.length === 0 ? null : loading && runs.length === 0 ? (
                <div className="security-scan-ui-list-skeleton" role="status" aria-label="Loading security runs">
                  <Skeleton />
                  <Skeleton />
                  <Skeleton />
                  <Skeleton />
                </div>
              ) : runs.length === 0 ? (
                <EmptyState
                  compact
                  icon={ShieldCheck}
                  title="no matching runs"
                  description="Start a scan above, or adjust the filters."
                />
              ) : (
                <ul className="security-scan-ui-run-list" aria-label="Security scan runs">
                  {runs.map((run) => (
                    <RunListRow
                      key={run.run_id}
                      run={run}
                      fresh={fresh}
                      selected={run.run_id === selectedId}
                      cancelling={cancelStates[run.run_id]?.pending ?? false}
                      analysisSessionId={analysisSessionIds[run.run_id]}
                      onSelect={() => selectRun(run.run_id)}
                      onCancel={() => void performCancel(run.run_id)}
                      onOpenChat={() => openAnalysisChat(run.run_id)}
                      buttonRef={(node) => {
                        if (node) runButtonRefs.current.set(run.run_id, node)
                        else runButtonRefs.current.delete(run.run_id)
                      }}
                    />
                  ))}
                </ul>
              )}
            </div>
          </PageSidebar>
        </Activity>

        {showMain ? (
          <PageMain className="security-scan-ui-main">
            {selected ? (
              <SecurityRunDetail
                key={selected.run_id}
                run={detail}
                summary={selectedSummary ?? selected}
                loading={detailLoading}
                error={detailError}
                narrow={narrow}
                retrying={retryStates[selected.run_id]?.pending ?? false}
                retryError={retryStates[selected.run_id]?.error ?? null}
                suggesting={suggestionState?.runId === selected.run_id && suggestionState.pending}
                suggestionError={suggestionState?.runId === selected.run_id ? suggestionState.error : null}
                suggestionMessage={suggestionState?.runId === selected.run_id ? suggestionState.message : null}
                reconciliation={reconciliation}
                actions={actions}
                backButtonRef={detailBackRef}
                onBack={leaveNarrowDetail}
                onRetry={performRetry}
                onCancel={() => void performCancel(selected.run_id)}
                onRequestSuggestions={performSuggestionRequest}
                analysisSessionId={analysisSessionIds[selected.run_id]}
                onOpenAnalysisChat={() => openAnalysisChat(selected.run_id)}
                cancelling={cancelStates[selected.run_id]?.pending ?? false}
                cancelError={cancelStates[selected.run_id]?.error ?? null}
              />
            ) : runs.length === 0 ? (
              <EmptyState
                icon={ShieldCheck}
                title="start a security scan"
                description="Use the sidebar form with an allowlisted repository. Leave the SHA blank to analyze the entire repository at HEAD, or paste a 40-character commit SHA. The scan uses the open chat composer model when Console exposes that selection; otherwise it uses the operator default."
              />
            ) : (
              <EmptyState
                icon={ShieldCheck}
                title="select a security run"
                description="Choose a run to inspect its commit, progress, security overview, evidence, and available guidance."
              />
            )}
          </PageMain>
        ) : null}
      </PageBody>
    </PageShell>
  )
}
