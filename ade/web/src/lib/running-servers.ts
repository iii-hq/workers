/**
 * The running servers of the engine's computer, for every chat on this page:
 * one store, which reads and observes only while somebody watches it.
 *
 * The worker's event names no chats, so each one is followed by a read of the
 * list. A server that restarts itself is still in the event while the list
 * has lost it: its row stays.
 */
import { useEffect, useSyncExternalStore } from 'react'
import {
  listServers,
  type RunningServer,
  SERVERS_CHANGED_FUNCTION_ID,
  type ServersAnswer,
} from '@/lib/backend/servers'
import { errorCode } from '@/lib/errors'
import { subscribeObserved } from '@/lib/observe-events'
import { type JobRecord, lastLines, readJob } from '@/lib/shell-job'

/** A server whose job ended without anybody stopping it. */
export interface EndedServer {
  jobId: string
  name: string
  ports: number[]
  folder?: string
  sessionId?: string
  endedAtMs: number
  output: string
}

export interface ServersState {
  servers: readonly RunningServer[]
  ended: readonly EndedServer[]
  /** False: this computer's ports can't be read. Undefined: not asked yet. */
  supported?: boolean
  readAtMs: number
  /** Which `localhost` they are on (`ServersAnswer`). */
  localhost?: string
}

const NOTHING: ServersState = { servers: [], ended: [], readAtMs: 0 }
const NONE: ReadonlySet<string> = new Set()

let state = NOTHING
let watchers = 0
let stopWatching: (() => void) | null = null
const listeners = new Set<() => void>()

function set(next: ServersState): void {
  state = next
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** The same port, chat and folder: a server that started again is there. */
export const samePlace = (
  a: { port: number; session_id?: string; folder?: string },
  b: { port: number; session_id?: string; folder?: string },
) => a.port === b.port && a.session_id === b.session_id && a.folder === b.folder

/** `before` with a new list; `announced` are the ids the event had. */
export function withAnswer(
  before: ServersState,
  answer: ServersAnswer,
  announced: ReadonlySet<string>,
): { state: ServersState; goneJobs: Map<string, RunningServer[]> } {
  const listed = new Set(answer.servers.map(({ id }) => id))
  const held = before.servers.filter(
    (server) =>
      announced.has(server.id) &&
      !listed.has(server.id) &&
      !answer.servers.some((other) => samePlace(other, server)),
  )
  const servers = [...answer.servers, ...held].sort((a, b) => a.port - b.port)
  const jobs = new Set(servers.map((server) => server.job_id))
  const goneJobs = new Map<string, RunningServer[]>()
  for (const server of before.servers) {
    if (!server.job_id || jobs.has(server.job_id)) continue
    goneJobs.set(server.job_id, [
      ...(goneJobs.get(server.job_id) ?? []),
      server,
    ])
  }
  return {
    goneJobs,
    state: {
      servers,
      ended: before.ended.filter(
        ({ ports, sessionId: session_id, folder }) =>
          !servers.some((server) =>
            ports.some((port) =>
              samePlace(server, { port, session_id, folder }),
            ),
          ),
      ),
      supported: answer.supported,
      readAtMs: answer.read_at_ms,
      localhost: answer.localhost,
    },
  }
}

/** The IDE worker's word for a job it doesn't have. */
const NO_SUCH_JOB = 'S211'
const JOB_TRIES = 3
const JOB_RETRY_MS = 2_000

/**
 * The record of a job that is over. The list has lost it, so nothing asks again
 * later: a read that failed is tried again while somebody looks.
 */
async function endedJob(jobId: string): Promise<JobRecord | null> {
  for (let tries = JOB_TRIES; ; tries -= 1) {
    try {
      return await readJob(jobId)
    } catch (err) {
      // No record: the worker restarted, and nobody knows how it ended.
      if (errorCode(err) === NO_SUCH_JOB || tries <= 1) return null
    }
    await new Promise((resolve) => setTimeout(resolve, JOB_RETRY_MS))
    if (watchers === 0) return null
  }
}

/** Keep it on screen when its job ended by itself. */
async function noteEnd(
  jobId: string,
  servers: readonly RunningServer[],
): Promise<void> {
  const job = await endedJob(jobId)
  if (job?.status !== 'finished' && job?.status !== 'failed') return
  if (job.stopped_by) return
  const [first] = servers
  if (!first || state.ended.some((ended) => ended.jobId === jobId)) return
  // It runs again, on one of its ports at least.
  if (
    state.servers.some((server) => servers.some((it) => samePlace(server, it)))
  )
    return
  set({
    ...state,
    ended: [
      ...state.ended,
      {
        jobId,
        name: first.name,
        ports: servers.map(({ port }) => port),
        folder: first.folder,
        sessionId: first.session_id,
        endedAtMs: job.finished_at_ms ?? Date.now(),
        output: lastLines([job.stdout, job.stderr].filter(Boolean).join('\n')),
      },
    ],
  })
}

/** Read the list now: after a change, and after a stop. */
export async function readServers(
  announced: ReadonlySet<string> = NONE,
): Promise<void> {
  const answer = await listServers(true).catch(() => null)
  // Two answers can arrive the other way round.
  if (!answer || answer.read_at_ms < state.readAtMs) return
  const next = withAnswer(state, answer, announced)
  set(next.state)
  for (const [jobId, servers] of next.goneJobs) void noteEnd(jobId, servers)
}

function start(): () => void {
  let over = false
  let stop: (() => void) | undefined
  subscribeObserved<Partial<ServersAnswer>>(
    SERVERS_CHANGED_FUNCTION_ID,
    { args: { all: true } },
    (event) =>
      void readServers(new Set(event?.servers?.map((server) => server.id))),
    { handler: 'iii::console::servers' },
  )
    .then((off) => {
      if (over) off()
      else stop = off
    })
    // Without the observer the list is as old as the panel's last opening.
    .catch(() => {})
  void readServers()
  return () => {
    over = true
    stop?.()
  }
}

/** Follow the servers until the returned function is called. */
export function watchServers(): () => void {
  watchers += 1
  if (watchers === 1) stopWatching = start()
  let over = false
  return () => {
    if (over) return
    over = true
    watchers -= 1
    if (watchers > 0) return
    stopWatching?.()
    stopWatching = null
  }
}

/** The servers as last read; followed while `watch`. */
export function useRunningServers(watch: boolean): ServersState {
  useEffect(() => (watch ? watchServers() : undefined), [watch])
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => state,
  )
}

/** Which `localhost` the servers are on, as last read. */
export const serversLocalhost = () => state.localhost

/** Whether ports can be read there, as far as somebody has asked. */
export function useServersSupported(): boolean {
  const read = () => state.supported !== false
  return useSyncExternalStore(subscribe, read, read)
}

/** Take one that stopped by itself off the screen. */
export function dismissEndedServer(jobId: string): void {
  set({
    ...state,
    ended: state.ended.filter((ended) => ended.jobId !== jobId),
  })
}

export function resetRunningServersForTests(): void {
  stopWatching?.()
  stopWatching = null
  watchers = 0
  set(NOTHING)
}
