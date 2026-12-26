/* Adding or starting the `document` worker, once the person said so. */

import type { Host } from '@iii-dev/console-ui'
import { isMissingFunction } from './read'

const WORKER = 'document'
const ASK_MS = 10_000
const POLL_MS = 1_000
const START_MS = 90_000

export interface WorkerState {
  /** `starting`: Compose runs it, its functions are not there yet. */
  is: 'absent' | 'stopped' | 'starting'
  /** The Compose file of this project. */
  file?: string
}

/** What Compose says of the worker in this project; null when it does not say,
    or when which project is this one cannot be told. Nothing is offered then. */
export async function readWorkerState(host: Host): Promise<WorkerState | null> {
  const list = await host.iii.call<{ projects?: unknown }>('compose::list', {}, { timeoutMs: ASK_MS }).catch(() => null)
  return workerState(list)
}

export function workerState(list: { projects?: unknown } | null): WorkerState | null {
  const projects = Array.isArray(list?.projects) ? (list.projects as { file?: unknown; containers?: unknown }[]) : []
  const named = projects.map((project) => ({
    file: typeof project?.file === 'string' ? project.file : undefined,
    containers: (Array.isArray(project?.containers) ? project.containers : []) as { container?: unknown; state?: unknown }[],
  }))
  // One engine can serve several projects, and an IDE can run in none of them:
  // this one has the IDE in it.
  const own = named.filter(({ containers }) => containers.some((entry) => entry?.container === 'ide'))
  if (own.length !== 1) return null
  const [{ file, containers }] = own
  const declared = containers.find((entry) => entry?.container === WORKER)
  if (declared === undefined) return { is: 'absent', file }
  return { is: ['starting', 'restarting', 'ready'].includes(String(declared.state)) ? 'starting' : 'stopped', file }
}

interface Operation {
  operation_id?: unknown
  status?: unknown
  error?: { message?: unknown } | null
  last_event?: { detail?: unknown } | null
}

const words = (value: unknown, otherwise: string) => (typeof value === 'string' && value !== '' ? value : otherwise)
const pause = () => new Promise<void>((done) => setTimeout(done, POLL_MS))

/* One setup for all documents of this page: a second one joins the first, and
   a tab that comes back finds it still running. */
let note: string | null = null
let running: Promise<void> | null = null
const listeners = new Set<() => void>()

function setNote(next: string | null) {
  note = next
  for (const listener of [...listeners]) listener()
}

/** What the setup is doing now, or null while none runs. */
export const setupNote = () => note
export const runningSetup = () => running

export function onSetupNote(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Resolves once the worker answers. */
export function bringWorker(host: Host, state: WorkerState): Promise<void> {
  running ??= bring(host, state).finally(() => {
    running = null
    setNote(null)
  })
  return running
}

async function bring(host: Host, state: WorkerState): Promise<void> {
  const project = state.file ? { file: state.file } : {}
  if (state.is === 'absent') {
    setNote('Adding the document worker…')
    await add(host, project)
  } else if (state.is === 'stopped') {
    setNote('Starting the document worker…')
    const outcome = await host.iii.call<Operation>('compose::up', { ...project, container: WORKER }, { timeoutMs: 600_000 })
    if (outcome?.status === 'failed') throw new Error(words(outcome.error?.message, 'It could not be started.'))
  }
  setNote('Waiting for it to start…')
  const until = Date.now() + START_MS
  for (;;) {
    try {
      await host.iii.call('document::detect', { bytes_base64: 'YSxiCg==', file_name: 'a.csv' }, { timeoutMs: ASK_MS })
      return
    } catch (error) {
      if (!isMissingFunction(error)) throw error
      if (Date.now() > until) throw new Error('It did not start. The Workers page has its log.')
    }
    await pause()
  }
}

async function add(host: Host, project: { file?: string }): Promise<void> {
  // crypto.randomUUID needs a secure page; a console on a LAN address is none.
  const id = `ide-document:${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`
  const accepted = await host.iii.call<Operation>('compose::add', { ...project, workers: [WORKER], operation_id: id }, { timeoutMs: 600_000 })
  if (accepted?.status === 'failed') throw new Error(words(accepted.error?.message, 'It could not be added.'))
  for (;;) {
    const now = await host.iii.call<Operation>('compose::operation', { operation_id: words(accepted?.operation_id, id) }, { timeoutMs: ASK_MS })
    if (now?.status === 'failed' || now?.status === 'cancelled') throw new Error(words(now.last_event?.detail, 'It could not be added.'))
    if (now?.status !== 'running') return
    await pause()
  }
}
