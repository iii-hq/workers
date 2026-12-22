/** Live reads of the company layer: the briefing and the agent profiles. */

import type { Host } from '@iii-dev/console-ui'
import { usePaneState } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useRef } from 'react'
import { fetchSummary } from './api-company'
import { LIVE_EVENTS } from './api'
import type { BriefingScope } from './company'
import { type Live, useRead } from './live'
import type { SummaryResponse, SummaryWindow } from './types'

/** A refresh follows an event at most this often: bursts of events make one read. */
const SUMMARY_GAP_MS = 800

/** The person's choices for the briefing, kept on the machine (not per pane). */
export function useBriefingSettings(): { scope: BriefingScope; setScope: (s: BriefingScope) => void; collapsed: boolean; setCollapsed: (c: boolean) => void } {
  const [scope, setScope] = usePaneState<BriefingScope>('control-plane:briefing:scope', 'since_last_look')
  const [collapsed, setCollapsed] = usePaneState<boolean>('control-plane:briefing:collapsed', false)
  return { scope, setScope, collapsed, setCollapsed }
}

/**
 * The last briefing of each window: sorting, filtering or closing a detail
 * mounts the page's list again, and it must not go back to a skeleton.
 */
const kept = new WeakMap<Host, Map<BriefingScope, SummaryResponse>>()

/**
 * The briefing of one window, read again on the events the page already
 * follows. An older control plane that does not know `since_last_look` is asked
 * for its own default window instead.
 */
export function useSummary(host: Host, scope: BriefingScope, enabled = true): Live<SummaryResponse> {
  const last = useRef(0)
  const read = useCallback(async () => {
    const wait = last.current + SUMMARY_GAP_MS - Date.now()
    if (wait > 0 && last.current > 0) await new Promise((r) => setTimeout(r, wait))
    last.current = Date.now()
    try {
      return { scope, summary: await fetchSummary(host.iii, scope as SummaryWindow) }
    } catch (cause) {
      if (scope !== 'since_last_look') throw cause
      return { scope, summary: await fetchSummary(host.iii, '24h' as SummaryWindow) }
    }
  }, [host, scope])
  const live = useRead(host, `summary:${scope}`, read, enabled ? LIVE_EVENTS : [])
  const answers = kept.get(host) ?? new Map<BriefingScope, SummaryResponse>()
  kept.set(host, answers)
  if (live.data) answers.set(live.data.scope, live.data.summary)
  // Another window is another question: ask it now, not at the next event.
  const { refresh } = live
  const asked = useRef(scope)
  useEffect(() => {
    if (asked.current === scope) return
    asked.current = scope
    refresh()
  }, [scope, refresh])
  const data = answers.get(scope) ?? null
  return { ...live, data, loading: data == null && live.error == null }
}

/** The person left Activity after seeing the briefing: the marker moves (per person, on the machine). */
export function useMarkSeen(onLeave: () => void, visible: boolean) {
  const seen = useRef(false)
  seen.current = seen.current || visible
  const leave = useRef(onLeave)
  leave.current = onLeave
  useEffect(() => () => {
    if (seen.current) leave.current()
  }, [])
}
