// iii cloud routes the page reads and writes as the person: `iii-cloud::api`
// (GET) and `iii-cloud::api::write` (the page's own, denied to agents). Paths
// are relative to an environment (`envId`) or, with `envId` null, to the team.

import type { Host } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react'
import { hubOf } from './hub'
import { plainMessage, workerError } from './model'
import type { DeploymentList, Status, WorkerError } from './types'

export type CloudWriteMethod = 'POST' | 'PUT' | 'PATCH' | 'DELETE'

export type Cloud<T> = {
  /** The answer's body for the current path; null before the first answer and right after the path changes. */
  data: T | null
  /** `message` is already a plain sentence; `code` is the cloud's (or the worker's), `status` the HTTP status. */
  error: WorkerError | null
  loading: boolean
  refetch: () => void
}

/**
 * `/teams/{team}/environments/{envId}{path}` (`envId` null: `/teams/{team}{path}`); null before there is a team.
 * The team is the project's, else the API key's. With `envId` null, a path that starts with `/teams/` is
 * already whole (Start reads other teams' projects).
 */
export function cloudPath(s: Status, envId: string | null, path: string): string | null {
  if (envId === null && path.startsWith('/teams/')) return path
  const team = s.project?.team?.id ?? s.connection.api_key?.team_id
  if (!team) return null
  return `/teams/${team}${envId === null ? '' : `/environments/${envId}`}${path}`
}

/** The `iii-cloud::api` payload: its `path` refuses `?`, so a query string becomes the `query` object. */
function payload(method: string, full: string, body?: unknown): Record<string, unknown> {
  const q = full.indexOf('?')
  const path = q < 0 ? full : full.slice(0, q)
  const query = q < 0 ? null : Object.fromEntries(new URLSearchParams(full.slice(q + 1)))
  return { method, path, ...(query ? { query } : {}), ...(body === undefined ? {} : { body }) }
}

type Failure = Error & { code: string; status?: number }
const fail = (e: { code: string; message: string; status?: number }): Failure =>
  Object.assign(new Error(plainMessage(e)), { code: e.code, status: e.status })

async function send<T>(host: Host, fn: string, input: Record<string, unknown>): Promise<T> {
  let out: { status?: unknown; body?: unknown } | null
  try {
    out = await host.iii.call(fn, input, { timeoutMs: 60_000 })
  } catch (err) {
    const message = errorMessage(err)
    // The SDK's own "Invocation timeout after 60000ms: …" carries no code.
    const code = errorCode(err) ?? (/invocation timeout|timed out/i.test(message) ? 'TIMEOUT' : undefined)
    throw fail(workerError(err, code, message))
  }
  const status = typeof out?.status === 'number' ? out.status : undefined
  if (status !== undefined && status >= 200 && status < 300) return out?.body as T
  // The cloud's error body is `{code, message, fix?}`; a 403 names the role, so its message is kept.
  const b = (out?.body ?? {}) as { code?: unknown; message?: unknown }
  throw fail({
    code: typeof b.code === 'string' ? b.code : status === 404 ? 'NOT_FOUND' : 'CLOUD_ERROR',
    message: typeof b.message === 'string' ? b.message : '',
    status,
  })
}

/** One whole route of iii cloud, once. Rejects with `code`, `status` and a plain `message`. */
export const cloudRead = <T>(host: Host, full: string) => send<T>(host, 'iii-cloud::api', payload('GET', full))

const asError = (err: unknown): WorkerError => {
  const e = err as Partial<Failure>
  return {
    code: e.code ?? 'ERROR',
    message: e.message ?? plainMessage({ code: 'ERROR', message: '' }),
    status: e.status,
  }
}

/**
 * GET one cloud route of `envId` (null: of the team) and keep it fresh: it reads again when the path
 * changes, when a deploy of that environment changes in the status (its events), when the status is
 * refreshed (the Refresh button, and the tab becoming visible or focused again), and on `refetch`. It never reads
 * on a timer: what changes while the page is open comes by events (`follow.ts`), and a page that wants a new read
 * calls `refetch`. An answer to an older request is dropped. `path` null reads nothing.
 */
export function useCloud<T>(host: Host, status: Status, envId: string | null, path: string | null): Cloud<T> {
  const full = path === null ? null : cloudPath(status, envId, path)
  const [state, setState] = useState<{ key: string | null; data: T | null; error: WorkerError | null; busy: boolean }>({
    key: null,
    data: null,
    error: null,
    busy: false,
  })
  const [tick, setTick] = useState(0)
  const seq = useRef(0)
  const refetch = useCallback(() => setTick((t) => t + 1), [])
  // The deploys of the env read (a whole `/teams/…` path names its own, else none): a deploy elsewhere reads nothing.
  const own =
    envId === null && path?.startsWith('/teams/') ? (path.match(/\/environments\/([^/?]+)/)?.[1] ?? '') : envId
  const deploys = status.deploys
    .filter((d) => own === null || d.environment_id === own)
    .map((d) => `${d.id}:${d.status}:${d.outcome}`)
    .join()
  const refreshed = status.refreshed_at

  useEffect(() => {
    const mine = ++seq.current
    if (!full) {
      setState({ key: null, data: null, error: null, busy: false })
      return
    }
    // Same route: keep showing the last answer while reading it again.
    setState((s) => (s.key === full ? { ...s, busy: true } : { key: full, data: null, error: null, busy: true }))
    // Only the newest request may answer: `seq` moved on means a newer one is out.
    send<T>(host, 'iii-cloud::api', payload('GET', full)).then(
      (data) => {
        if (mine === seq.current) setState({ key: full, data, error: null, busy: false })
      },
      (err) => {
        if (mine === seq.current) setState((s) => ({ ...s, key: full, error: asError(err), busy: false }))
      },
    )
  }, [host, full, deploys, refreshed, tick])

  const fresh = state.key === full
  return {
    data: fresh ? state.data : null,
    error: fresh ? state.error : null,
    loading: full !== null && (!fresh || state.busy),
    refetch,
  }
}

/**
 * Every environment's `/deployments`, read once per refresh by the shell and shared with the pages inside it;
 * a page outside the shell reads its own (`useDeployments`).
 */
export const Feeds = createContext<Record<string, Cloud<DeploymentList>> | null>(null)
const PENDING: Cloud<DeploymentList> = { data: null, error: null, loading: true, refetch: () => undefined }

const IDLE: Cloud<DeploymentList> = { data: null, error: null, loading: false, refetch: () => undefined }

/** `envId` null reads nothing (an environment that may not exist). */
export function useDeployments(host: Host, status: Status, envId: string | null): Cloud<DeploymentList> {
  const shared = useContext(Feeds)
  const own = useCloud<DeploymentList>(host, status, envId, shared || envId === null ? null : '/deployments')
  if (envId === null) return IDLE
  return shared ? (shared[envId] ?? PENDING) : own
}

/**
 * One change in iii cloud through `iii-cloud::api::write`. `key` is its `idempotency_key`: a call that may be
 * clicked again (a retry after a timeout) passes the same key each time, so iii cloud does it once; without one,
 * every call is a new change. Resolves the cloud's body; rejects with `code`, `status` and a plain
 * `message` (read them with `errorCode`/`errorMessage`). Secret values never go here: `iii-cloud::secret`.
 */
export function cloudWrite<T = unknown>(
  host: Host,
  status: Status,
  envId: string | null,
  method: CloudWriteMethod,
  path: string,
  body?: unknown,
  key: string = crypto.randomUUID(),
  /** The plan's fingerprint when the change approves one (`deployments.create` with a confirmation): `If-Match`. */
  ifMatch?: string,
): Promise<T> {
  const full = cloudPath(status, envId, path)
  if (!full) return Promise.reject(fail({ code: 'NO_TEAM', message: 'Choose a project first.' }))
  const sent = send<T>(host, 'iii-cloud::api::write', {
    ...payload(method, full, body),
    idempotency_key: key,
    ...(ifMatch === undefined ? {} : { if_match: ifMatch }),
  })
  // A variable set or deleted makes the checks before it stale (the worker marks it, an outcome it can't know
  // included): once the write settles, the page reads the status again, so Deploy locks and Check asks for another.
  if ((method === 'PUT' || method === 'DELETE') && /^\/variables\/[^/?]+/.test(path)) {
    sent.finally(() => void hubOf(host).refresh(false)).catch(() => {})
  }
  return sent
}
