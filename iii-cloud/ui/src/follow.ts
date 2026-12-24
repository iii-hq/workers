// Live streams of iii cloud, pushed: the worker reads the cloud's event stream and calls `iii-cloud::on-log` or
// `iii-cloud::on-stream` for each event; this page observes that call (filtered to its own `follow_id`) and gets it
// over the engine's websocket. Nothing here reads on a timer.

import type { Host } from '@iii-dev/console-ui'
import { useCallback, useEffect, useRef, useState } from 'react'
import { plainMessage } from './model'
import type { Machines } from './types'

export type LogLine = {
  time?: string
  source?: string
  deployment_id?: string | null
  group?: string | null
  worker: string | null
  level?: string
  message: string
  trace_id?: string | null
  span_id?: string | null
}

/** `iii-cloud::on-log`: a line, a gap (lines dropped) or the end, with the reason it ended. */
export type LogEvent = {
  follow_id: string
  environment_id: string
  type: 'line' | 'gap' | 'end'
  line?: LogLine
  missed?: number
  reason?: string
  /** With `reason: "refused"`: the refusal's own sentence. */
  message?: string
}

export type DeploymentEvent = {
  type: 'stage' | 'log' | 'status' | 'ping'
  at: string
  stage?: {
    name: string
    status: string
    detail?: string | null
    started_at?: string | null
    finished_at?: string | null
  }
  status?: string
  log?: LogLine
}
export type MachinesEvent = {
  type: 'snapshot' | 'scale' | 'ping'
  at: string
  machines?: Machines
  scale?: { at: string; group: string; from: number; to: number; reason?: string }
  resync?: { reason: string }
}

/** `iii-cloud::on-stream`: the cloud's own event, or the end with the reason it ended. */
export type StreamEvent<E> = {
  follow_id: string
  environment_id: string
  kind: 'deployment' | 'machines'
  type: 'event' | 'end'
  event?: E
  reason?: string
  /** With `reason: "refused"`: the refusal's own sentence. */
  message?: string
}

export type FollowSpec =
  | { fn: 'logs'; environment_id: string; worker?: string }
  | { fn: 'stream'; kind: 'machines'; environment_id: string }
  | { fn: 'stream'; kind: 'deployment'; environment_id: string; deployment_id: string }

/** `on` as the console has it: its third argument goes to the engine with the handler. */
type On = <E>(id: string, handler: (e: E) => void, options: { observable: false }) => () => void

/**
 * Open a follow: listen first (the page picks the `follow_id`, so no event can arrive before it listens), then ask
 * the worker to open it. The returned function closes it. `onEvent` gets each `on-log` / `on-stream` payload.
 */
export function follow<E>(
  host: Host,
  spec: FollowSpec,
  onEvent: (e: E) => void,
  /** The worker answered the open: from here the follow is live. */
  onOpened?: () => void,
): () => void {
  const id = crypto.randomUUID()
  const on = spec.fn === 'logs' ? 'iii-cloud::on-log' : 'iii-cloud::on-stream'
  const handler = `iii::iii-cloud-ui::${spec.fn}::${id}`
  const { fn: _fn, ...request } = spec
  // Nobody else may observe what this page gets: the lines are whole here, and an agent reads them with their secrets
  // hidden. The worker hides them here too when the handler can be observed.
  const off = (host.iii as { on: On }).on<E>(handler, onEvent, { observable: false })
  const unobserve = host.iii.observe(
    { function_id: on, filters: { 'input.follow_id': { $eq: id } } },
    `${handler}::${host.iii.browserId}`,
  )
  let open = true
  // A refusal (not signed in, no project) is an end like any other: the page falls back to what it read once.
  // The refusal's own sentence rides on the end, so the page says why (signed out, not allowed...) and not only "refused".
  host.iii
    .call(`iii-cloud::${spec.fn}::follow`, { ...request, follow_id: id })
    .then(() => {
      if (open) onOpened?.()
    })
    .catch((err: unknown) => {
      const e = err as { code?: string; message?: string } | null
      const message = e?.message ? plainMessage({ code: e.code ?? '', message: e.message }) : undefined
      if (open) onEvent({ follow_id: id, type: 'end', reason: 'refused', ...(message ? { message } : {}) } as E)
    })
  return () => {
    open = false
    unobserve()
    off()
    void host.iii.call(`iii-cloud::${spec.fn}::unfollow`, { follow_id: id }).catch(() => undefined)
  }
}

/** Follow while `spec` is set (and while its key is the same); `onEvent` is always the latest one passed. */
function useFollow<E>(host: Host, spec: FollowSpec | null, onEvent: (e: E) => void, again = 0) {
  const latest = useRef(onEvent)
  latest.current = onEvent
  const key = spec ? JSON.stringify(spec) : null
  useEffect(() => {
    if (!spec) return
    return follow<E>(host, spec, (e) => latest.current(e))
  }, [host, key, again])
}

/** What a stream's `end` says, in words. */
export const ENDED: Record<string, string> = {
  stream_ended: 'iii cloud closed the stream.',
  time_limit: 'Following stops after 30 minutes. Follow again to keep going.',
  not_connected: 'You are not signed in to iii cloud.',
  not_allowed: 'Your sign-in is not allowed to follow this environment’s logs.',
  not_found: 'iii cloud does not know this environment.',
  error: 'iii cloud answered with an error.',
  unreachable: 'iii cloud could not be reached.',
  refused: 'The iii cloud worker could not open the follow.',
}

const MAX_LINES = 500

/**
 * A deployment's events as they happen: its log lines (newest first, as `/logs` answers), the stage and status
 * events (`marks` counts them, so a page can read what they change), the last status, and why the follow ended.
 * The stream replays what the cloud kept, so a page that opens late still has the whole log.
 */
export function useDeploymentEvents(host: Host, envId: string, deploymentId: string | null) {
  const [state, setState] = useState<{
    key: string
    lines: LogLine[]
    marks: number
    status: string | null
    ended: string | null
  }>({
    key: '',
    lines: [],
    marks: 0,
    status: null,
    ended: null,
  })
  const key = deploymentId ? `${envId}/${deploymentId}` : ''
  const [again, setAgain] = useState(0)
  useFollow<StreamEvent<DeploymentEvent>>(
    host,
    deploymentId ? { fn: 'stream', kind: 'deployment', environment_id: envId, deployment_id: deploymentId } : null,
    (e) =>
      setState((s) => {
        const mine = s.key === key ? s : { key, lines: [], marks: 0, status: null, ended: null }
        if (e.type === 'end') return { ...mine, ended: e.reason ?? 'ended' }
        const ev = e.event
        if (!ev) return mine
        if (ev.type === 'log' && ev.log) return { ...mine, lines: [ev.log, ...mine.lines].slice(0, MAX_LINES) }
        if (ev.type === 'stage' || ev.type === 'status')
          return {
            ...mine,
            marks: mine.marks + 1,
            status: ev.type === 'status' ? (ev.status ?? mine.status) : mine.status,
          }
        return mine
      }),
    again,
  )
  // The stream replays what the cloud kept: following again starts from nothing.
  const restart = useCallback(() => {
    setState({ key, lines: [], marks: 0, status: null, ended: null })
    setAgain((n) => n + 1)
  }, [key])
  return { ...(state.key === key ? state : { key, lines: [], marks: 0, status: null, ended: null }), follow: restart }
}

/** The environment's machines as the cloud pushes them: the last snapshot, and how many arrived (`snapshots`). */
export function useMachinesStream(host: Host, envId: string, on: boolean) {
  const [state, setState] = useState<{ key: string; machines: Machines | null; snapshots: number }>({
    key: '',
    machines: null,
    snapshots: 0,
  })
  useFollow<StreamEvent<MachinesEvent>>(
    host,
    on ? { fn: 'stream', kind: 'machines', environment_id: envId } : null,
    (e) => {
      const m = e.event?.type === 'snapshot' ? e.event.machines : undefined
      if (m) setState((s) => ({ key: envId, machines: m, snapshots: (s.key === envId ? s.snapshots : 0) + 1 }))
    },
  )
  return state.key === envId ? state : { key: envId, machines: null, snapshots: 0 }
}
