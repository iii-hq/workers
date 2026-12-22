/** What the person started from New work and has not opened yet, and the answer of an agent that finished (review 2.5). */

import type { Host } from '@iii-dev/console-ui'
import { useCallback, useEffect, useState } from 'react'
import { fetchResult, fetchStarted, openedWork } from './api-company'
import { money } from './company'
import { useRead } from './live'
import { tookText } from './schedules-model'
import type { ActivityResult, StartedWork } from './types'

export type StartedMood = 'running' | 'waits' | 'done' | 'failed' | 'stopped'

/** A session between turns has finished what it was asked. */
export function startedMood(work: Pick<StartedWork, 'observed_state'>): StartedMood {
  switch (work.observed_state) {
    case 'completed':
      return 'done'
    case 'failed':
    case 'stopped':
      return work.observed_state
    case 'waiting':
      return 'waits'
    default:
      return 'running'
  }
}

export const isOver = (mood: StartedMood) => mood !== 'running' && mood !== 'waits'

/** "4 min": the seconds matter only under a minute. */
export const lasted = (ms: number) => (ms < 60_000 ? `${Math.max(0, Math.floor(ms / 1000))} s` : tookText(Math.floor(ms / 60_000) * 60_000))

/** How long it took, or has been going, and what it cost where that was measured. */
export function startedFacts(work: Pick<StartedWork, 'observed_state' | 'started_at' | 'finished_at' | 'cost_usd'>, now: number): string[] {
  const until = work.finished_at ?? (isOver(startedMood(work)) ? null : now)
  return [until != null ? lasted(until - work.started_at) : null, work.cost_usd != null ? money(work.cost_usd) : null].filter((f): f is string => f != null)
}

const CHANGES = ['control-plane::on-activity-changed']
const SAMPLES = [...CHANGES, 'control-plane::on-resources-sampled']

export interface Started {
  items: StartedWork[]
  /** It was opened in the chat, or put away. */
  leave: (activityId: string) => void
  refresh: () => void
}

/** `openId`: the detail that is open. Its row stays while it is, and leaves the list with it. */
export function useStarted(host: Host, openId: string | null): Started {
  const [moving, setMoving] = useState(false)
  const [left, setLeft] = useState<ReadonlySet<string>>(new Set())
  const read = useRead(host, 'started', useCallback(() => fetchStarted(host.iii), [host]), moving ? SAMPLES : CHANGES)
  const items = (read.data ?? []).filter((w) => !left.has(w.activity_id))
  const anyMoving = items.some((w) => !isOver(startedMood(w)))
  useEffect(() => setMoving(anyMoving), [anyMoving])
  const leave = useCallback(
    (id: string) => {
      setLeft((ids) => new Set(ids).add(id))
      void openedWork(host.iii, id)
    },
    [host],
  )
  const open = openId != null && items.some((w) => w.activity_id === openId)
  useEffect(() => {
    if (open && openId) return () => leave(openId)
  }, [open, openId, leave])
  return { items, leave, refresh: read.refresh }
}

/** The answer of an agent that finished, read again when the activity changes; null until it is known. */
export function useResult(host: Host, activityId: string | null, rev: number | null | undefined): { result: ActivityResult | null; loading: boolean } {
  const [state, setState] = useState<{ result: ActivityResult | null; loading: boolean }>({ result: null, loading: activityId != null })
  // biome-ignore lint/correctness/useExhaustiveDependencies: `rev` is when it changed
  useEffect(() => {
    if (!activityId) return
    let stale = false
    fetchResult(host.iii, activityId)
      .then((result) => !stale && setState({ result, loading: false }))
      .catch(() => !stale && setState((s) => ({ ...s, loading: false })))
    return () => {
      stale = true
    }
  }, [host, activityId, rev])
  return state
}
