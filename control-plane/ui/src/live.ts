import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  type DetailSnapshot,
  fetchDetail,
  fetchGraph,
  fetchCores,
  fetchResources,
  fetchWork,
  LIVE_EVENTS,
  SAMPLE_EVENTS,
  type WorkSnapshot,
} from './api'
import type { GraphResponse, ResourcesSummary } from './types'

export interface Live<T> {
  data: T | null
  /** True until the first answer. */
  loading: boolean
  /** The last failure, kept while the previous answer stays in `data`. */
  error: string | null
  live: boolean
  refresh: () => void
}

/** Wraps an `iii.call` failure into the text the page shows. */
async function guarded<T>(fn: () => Promise<T>): Promise<T> {
  try {
    return await fn()
  } catch (cause) {
    throw new Error(errorMessage(cause))
  }
}

/**
 * Work, attention, projects and status, refetched when an activity or an
 * attention item changes. `useWorkerLive` drops its data on an error, so the
 * last good answer is kept here: the page greys it out instead of blanking.
 */
export function useWork(host: Host): Live<WorkSnapshot> {
  const fetch = useCallback(() => guarded(() => fetchWork(host.iii)), [host])
  const live = useWorkerLive<WorkSnapshot>({
    iii: host.iii,
    sources: LIVE_EVENTS,
    fetch,
    handlerId: 'iii::control-plane-ui::work',
  })
  const last = useRef<WorkSnapshot | null>(null)
  if (live.data) last.current = live.data
  return {
    data: live.data ?? last.current,
    loading: live.loading && last.current == null,
    error: live.error,
    live: live.live,
    refresh: live.refresh,
  }
}

export interface MachineLive {
  summary: ResourcesSummary | null
  /** Each core's load in percent, read with every sample; null without the system worker. */
  perCore: readonly number[] | null
}

/** The machine's numbers, live: re-read on each sample of the control plane. */
export function useMachine(host: Host): MachineLive {
  const fetch = useCallback(() => guarded(() => fetchResources(host.iii)), [host])
  const live = useWorkerLive<ResourcesSummary>({
    iii: host.iii,
    sources: SAMPLE_EVENTS,
    fetch,
    handlerId: 'iii::control-plane-ui::resources',
  })
  const [perCore, setPerCore] = useState<readonly number[] | null>(null)
  const sampled = live.data?.machine?.sampled_at ?? null
  const measured = live.data?.machine?.cpu_percent != null
  // biome-ignore lint/correctness/useExhaustiveDependencies: one read per sample, so the columns and the total agree
  useEffect(() => {
    if (!measured) return
    let stale = false
    fetchCores(host.iii)
      .then((cores) => !stale && setPerCore(cores))
      .catch(() => !stale && setPerCore(null))
    return () => {
      stale = true
    }
  }, [host, measured, sampled])
  return { summary: live.data, perCore }
}

/** One activity's record, refetched when that activity changes. */
export function useDetail(host: Host, activityId: string | null): Live<DetailSnapshot> {
  const fetch = useCallback(
    () => guarded(() => (activityId ? fetchDetail(host.iii, activityId) : Promise.reject(new Error('No activity')))),
    [host, activityId],
  )
  const sources = useMemo(
    () =>
      activityId
        ? LIVE_EVENTS.slice(0, 3).map((function_id) => ({
            function_id,
            filters: { 'input.activity_id': { $eq: activityId } },
          }))
        : [],
    [activityId],
  )
  const live = useWorkerLive<DetailSnapshot>({
    iii: host.iii,
    sources,
    fetch,
    handlerId: 'iii::control-plane-ui::detail',
  })
  return { ...live, loading: live.loading }
}

/** The relations of the selected node on the map, read on demand. */
export function useRelations(host: Host, activityId: string | null): GraphResponse | null {
  const [graph, setGraph] = useState<GraphResponse | null>(null)
  useEffect(() => {
    setGraph(null)
    if (!activityId) return
    let stale = false
    fetchGraph(host.iii, activityId)
      .then((g) => !stale && setGraph(g))
      .catch(() => undefined)
    return () => {
      stale = true
    }
  }, [host, activityId])
  return graph
}

/** One read refetched on the given events; the last good answer stays while a refresh fails. */
export function useRead<T>(host: Host, handlerId: string, read: () => Promise<T>, sources: readonly string[]): Live<T> {
  const fetch = useCallback(() => guarded(read), [read])
  const live = useWorkerLive<T>({ iii: host.iii, sources, fetch, handlerId: `iii::control-plane-ui::${handlerId}` })
  const last = useRef<T | null>(null)
  if (live.data) last.current = live.data
  return { data: live.data ?? last.current, loading: live.loading && last.current == null, error: live.error, live: live.live, refresh: live.refresh }
}
