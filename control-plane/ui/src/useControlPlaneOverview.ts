import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { ALL_PROJECTS } from '../../src/model'
import { summaryIsFresh } from '../../src/summary'
import type { ControlPlaneData, ControlPlaneQuestion } from '../../src/types'
import type { RefreshResult, WriterSnapshot } from '../../src/writer'

export interface SummaryState extends WriterSnapshot {
  fresh: boolean
  loading: boolean
  refreshing: boolean
  refresh(): void
  now: number
}
export interface ControlPlaneOverviewData extends ControlPlaneData {
  fresh: boolean
  updating: boolean
  assumptionsFresh: boolean
  scope: string
  refresh(): void
  summary: SummaryState
  availability: { github: boolean }
  prs_interval_min: number
  decidedCursor?: string
  loadMoreDecided(): void
}
type Overview = ControlPlaneData & {
  summary: WriterSnapshot & { fresh: boolean }
  availability: ControlPlaneOverviewData['availability']
  prs_interval_min: number
}
type Part = 'overview' | 'needs' | 'runs' | 'prs' | 'decided' | 'assumptions'
const PARTS: Part[] = ['overview', 'needs', 'runs', 'prs', 'decided', 'assumptions']
const idleSummary: Overview['summary'] = {
  writing: false,
  result: null,
  valid_hash: null,
  checked_at: null,
  error: null,
  unavailable: false,
  fresh: false,
}
function emptyData(): ControlPlaneData {
  return {
    as_of: '',
    sourceHash: '',
    projects: [],
    board: null,
    tickets: [],
    releases: [],
    releaseCatalog: [],
    runs: [],
    items: [],
    questions: [],
    prs: [],
    repositories: [],
    median_decision_wait_ms: null,
    loading: { board: true, sessions: true, needsYou: true, questions: true, prs: true },
    errors: { board: null, sessions: null, needsYou: null, questions: null, prs: null },
  }
}

export function useControlPlaneOverview(host: Host, scope = ALL_PROJECTS): ControlPlaneOverviewData {
  const iii = host.iii
  const id = useId().replace(/[^a-z0-9]/gi, '')
  const refetchAll = useRef<() => void>(() => {})
  const [checked, setChecked] = useState<Set<Part>>(new Set())
  const loadedScope = useRef(scope)
  // One observer routes changes to the named parts. Only PRs contain no chat or answer text.
  const prs = useWorkerLive({
    iii,
    handlerId: `control-plane-prs-${id}`,
    sources: [],
    remember: ['control-plane::prs::list', { scope }],
    fetch: async () => {
      const result = await iii.call<Pick<ControlPlaneData, 'prs'> & { error: string | null }>(
        'control-plane::prs::list', { scope },
      )
      if (result.error) throw new Error(result.error)
      return result.prs
    },
  })
  const refreshPrs = prs.refresh
  const [snapshot, setSnapshot] = useState<{
    scope: string
    data: ControlPlaneData
    summary: Overview['summary']
    availability: Overview['availability']
    interval: number
  }>(() => ({
    scope,
    data: emptyData(),
    summary: idleSummary,
    availability: { github: false },
    interval: 5,
  }))
  const [sourceErrors, setSourceErrors] = useState<Partial<Record<Part, string | null>>>({})
  const [assumptions, setAssumptions] = useState<ControlPlaneQuestion[]>([])
  const [decided, setDecided] = useState<ControlPlaneQuestion[]>([])
  const [decidedCursor, setDecidedCursor] = useState<string>()
  const [refreshing, setRefreshing] = useState(false)
  const [now, setNow] = useState(Date.now)
  const [loadNext, setLoadNext] = useState<() => void>(() => () => {})
  const refresh = useCallback(() => refetchAll.current(), [])

  useEffect(() => {
    let active = true
    const sequence: Partial<Record<Part, number>> = {}
    setChecked(new Set())
    setSnapshot((previous) => previous.scope === scope ? previous : {
      scope,
      data: emptyData(),
      summary: idleSummary,
      availability: { github: false },
      interval: 5,
    })
    setSourceErrors({})
    if (loadedScope.current !== scope) {
      loadedScope.current = scope
      setAssumptions([])
      setDecided([])
      setDecidedCursor(undefined)
    }
    const update = (patch: Partial<ControlPlaneData>) =>
      setSnapshot((previous) => ({ ...previous, data: { ...previous.data, ...patch } }))
    const fetchPart = async (part: Part, cursor?: string) => {
      const mine = (sequence[part] = (sequence[part] ?? 0) + 1)
      const current = () => active && mine === sequence[part]
      try {
        let partError: string | null = null
        if (part === 'prs') {
          refreshPrs()
          return
        }
        if (part === 'overview') {
          const versions = { ...sequence }
          const next = await iii.call<Overview>('control-plane::overview', { scope })
          if (!current()) return
          setSnapshot((previous) => ({
            scope,
            data: {
              ...next,
              ...(sequence.needs !== versions.needs ? { items: previous.data.items } : {}),
              ...(sequence.runs !== versions.runs ? { runs: previous.data.runs } : {}),
              ...(sequence.decided !== versions.decided
                ? { median_decision_wait_ms: previous.data.median_decision_wait_ms }
                : {}),
            },
            summary: next.summary,
            availability: next.availability,
            interval: next.prs_interval_min,
          }))
        } else if (part === 'needs') {
          const next = await iii.call<Pick<ControlPlaneData, 'items'>>('control-plane::needs-you::list', { scope })
          if (current())
            setSnapshot((previous) => ({
              ...previous,
              data: {
                ...previous.data,
                loading: { ...previous.data.loading, needsYou: false },
                items: next.items,
              },
            }))
        } else if (part === 'runs') {
          const next = await iii.call<{ runs: ControlPlaneData['runs']; error: string | null }>(
            `control-plane::${part}::list`,
            { scope },
          )
          partError = next.error
          if (current())
            setSnapshot((previous) => ({
              ...previous,
              data: {
                ...previous.data,
                [part]: next[part],
                loading: { ...previous.data.loading, sessions: false },
              },
            }))
        } else if (part === 'decided') {
          const next = await iii.call<{
            questions: ControlPlaneQuestion[]
            cursor?: string
            median_decision_wait_ms: number | null
          }>('control-plane::decided::list', { scope, ...(cursor ? { cursor } : {}) })
          if (!current()) return
          setDecided((previous) => (cursor ? [...previous, ...next.questions] : next.questions))
          setDecidedCursor(next.cursor)
          setLoadNext(() => () => {
            if (next.cursor) void fetchPart('decided', next.cursor)
          })
          update({ median_decision_wait_ms: next.median_decision_wait_ms })
        } else if (part === 'assumptions') {
          const all = await iii.call<{ questions: ControlPlaneQuestion[] }>('control-plane::assumptions::list', {
            scope,
          })
          if (!current()) return
          setAssumptions(all.questions)
        }
        if (current()) {
          setChecked((previous) => {
            const next = new Set(previous)
            if (partError) next.delete(part)
            else next.add(part)
            return next
          })
          setSourceErrors((previous) => ({ ...previous, [part]: partError }))
        }
      } catch (error) {
        if (!current()) return
        setChecked((previous) => {
          const next = new Set(previous)
          next.delete(part)
          return next
        })
        setSourceErrors((previous) => ({ ...previous, [part]: errorMessage(error) }))
        const field =
          part === 'runs'
              ? 'sessions'
              : part === 'decided' || part === 'assumptions'
                ? 'questions'
                : part === 'needs'
                  ? 'needsYou'
                  : 'board'
        setSnapshot((previous) => ({
          ...previous,
          data: {
            ...previous.data,
            loading: { ...previous.data.loading, [field]: false },
          },
        }))
      }
    }
    const refetch = (parts: Part[]) => {
      for (const part of parts) void fetchPart(part)
    }
    const handler = `control-plane-ui-${id}`
    const off = iii.on<{ scope: string; parts: string[] }>(handler, (event) => {
      if (event.scope !== scope) return
      const changed = new Set<Part>()
      for (const part of event.parts) {
        if (part === 'items') changed.add('needs')
        else if (part === 'runs') changed.add('runs')
        else if (part === 'prs') changed.add('prs')
        else if (part === 'errors') {
          changed.add('overview')
          changed.add('prs')
        } else if (part === 'questions') {
          changed.add('overview')
          changed.add('decided')
          changed.add('assumptions')
        } else changed.add('overview')
      }
      refetch([...changed])
    })
    const unobserve = iii.observe('control-plane::on-changed', `${handler}::${iii.browserId}`)
    const watch = () => {
      setNow(Date.now())
      void iii.call('control-plane::watch', { scope }).catch(() => {})
    }
    const reconnect = iii.addConnectionStateListener((state) => {
      if (state !== 'connected') return
      refetch(PARTS.filter((part) => part !== 'prs'))
      watch()
    })
    refetchAll.current = () => refetch(PARTS)
    refetch(PARTS.filter((part) => part !== 'prs'))
    watch()
    const timer = setInterval(watch, 60_000)
    return () => {
      active = false
      setChecked(new Set())
      refetchAll.current = () => {}
      clearInterval(timer)
      reconnect()
      unobserve()
      off()
    }
  }, [iii, scope, id, refreshPrs])

  const refreshSummary = useCallback(() => {
    setRefreshing(true)
    void iii
      .call<RefreshResult>('control-plane::summary::refresh', { scope })
      .then(
        (result) => {
          setSnapshot((previous) =>
            previous.scope === scope
              ? {
                  ...previous,
                  summary: {
                    ...result,
                    fresh: !result.error && result.checked_at != null && summaryIsFresh(Date.parse(result.checked_at)),
                  },
                }
              : previous,
          )
        },
        (error) => {
          setSnapshot((previous) =>
            previous.scope === scope
              ? { ...previous, summary: { ...previous.summary, error: errorMessage(error), fresh: false } }
              : previous,
          )
        },
      )
      .finally(() => setRefreshing(false))
  }, [iii, scope])

  return useMemo(() => {
    const data = snapshot.scope === scope ? snapshot.data : emptyData()
    const questions = new Map(
      [...assumptions, ...decided, ...data.questions].map((question) => [question.key, question]),
    )
    const boardCurrent = checked.has('overview') && !data.errors.board && !data.errors.questions
    return {
      ...data,
      fresh: boardCurrent && checked.has('needs') && checked.has('runs') && !data.errors.sessions && !data.errors.needsYou,
      assumptionsFresh: boardCurrent && checked.has('assumptions'),
      updating: (!prs.fresh && prs.loading) || PARTS.some((part) => part !== 'prs' && !checked.has(part) && !sourceErrors[part]),
      prs: prs.data ?? [],
      loading: { ...data.loading, prs: !prs.data && prs.loading },
      errors: {
        board: sourceErrors.overview ?? data.errors.board,
        sessions: sourceErrors.runs ?? data.errors.sessions,
        needsYou: sourceErrors.needs ?? data.errors.needsYou,
        questions: sourceErrors.decided ?? sourceErrors.assumptions ?? data.errors.questions,
        prs: prs.error,
      },
      scope,
      questions: [...questions.values()].sort((a, b) => b.askedAt - a.askedAt),
      refresh,
      summary: {
        ...snapshot.summary,
        loading: data.loading.board,
        refreshing,
        refresh: refreshSummary,
        now,
      },
      availability: snapshot.availability,
      prs_interval_min: snapshot.interval,
      decidedCursor: checked.has('decided') ? decidedCursor : undefined,
      loadMoreDecided: loadNext,
    }
  }, [
    snapshot,
    checked,
    prs.data,
    prs.error,
    prs.fresh,
    prs.loading,
    scope,
    sourceErrors,
    assumptions,
    decided,
    decidedCursor,
    loadNext,
    refresh,
    refreshSummary,
    refreshing,
    now,
  ])
}
