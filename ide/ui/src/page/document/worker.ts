/* Adding or starting the `document` worker, once the person said so. */

import type { Host } from '@iii-dev/console-ui'
import { composeOperations, GIVE_UP_MS } from '../new-worker'
import { isMissingFunction, problemOf } from './read'

const WORKER = 'document'
const ASK_MS = 10_000
const START_MS = 90_000
/** By then a page that is connected again hears events again. */
const HEARS_AGAIN_MS = 3_000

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
    containers: (Array.isArray(project?.containers) ? project.containers : []) as {
      container?: unknown
      state?: unknown
    }[],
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

/** Calls `look` now, and again when an event says that something changed or
    the page is connected again, until it says yes. After `ms` it is called a
    last time. */
function waitUntil(
  host: Host,
  listen: (changed: () => void) => () => void,
  look: () => Promise<boolean>,
  { ms, late }: { ms: number; late: string },
): Promise<void> {
  return new Promise((resolve, reject) => {
    let over = false
    let looking = false
    let again = false
    let due = false
    const end = (settle: () => void) => {
      if (over) return
      over = true
      clearTimeout(timer)
      clearTimeout(afterwards)
      for (const off of offs) off()
      settle()
    }
    const check = async (): Promise<void> => {
      again = looking
      if (over || looking) return
      looking = true
      try {
        // An answer that got lost says nothing.
        const done = await look().catch((error) => {
          if (problemOf(error).problem === 'silent') return false
          throw error
        })
        if (done) end(resolve)
        else if (due) end(() => reject(new Error(late)))
      } catch (error) {
        end(() => reject(error))
      }
      looking = false
      // Something changed while it looked.
      if (again) void check()
    }
    const timer = setTimeout(() => {
      due = true
      void check()
    }, ms)
    let afterwards: ReturnType<typeof setTimeout> | undefined
    // Before the first look, so that nothing happens unseen between the two.
    const offs = [
      listen(() => void check()),
      // What happened while the connection was gone is not sent again, nor what
      // happens until the page is heard as an observer again.
      host.iii.addConnectionStateListener((state) => {
        if (state !== 'connected') return
        void check()
        clearTimeout(afterwards)
        afterwards = setTimeout(() => void check(), HEARS_AGAIN_MS)
      }),
    ]
    void check()
  })
}

let waits = 0

/** Hears of every change to what the engine can call. */
function onFunctions(host: Host, changed: () => void): () => void {
  const id = `iii::shell-ui::document-functions::${++waits}`
  const offHandler = host.iii.on(id, changed)
  let offObserver = () => {}
  try {
    offObserver = host.iii.observe({ function_id: 'engine::on-functions-changed' }, `${id}::${host.iii.browserId}`)
  } catch {
    // Not connected now: the page looks again when it is.
  }
  return () => {
    offObserver()
    offHandler()
  }
}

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
  await waitUntil(host, (changed) => onFunctions(host, changed), () => answers(host), {
    ms: START_MS,
    late: 'It did not start. The Workers page has its log.',
  })
}

async function answers(host: Host): Promise<boolean> {
  try {
    await host.iii.call('document::detect', { bytes_base64: 'YSxiCg==', file_name: 'a.csv' }, { timeoutMs: ASK_MS })
    return true
  } catch (error) {
    if (isMissingFunction(error)) return false
    throw error
  }
}

async function add(host: Host, project: { file?: string }): Promise<void> {
  // crypto.randomUUID needs a secure page; a console on a LAN address is none.
  const id = `ide-document:${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`
  const accepted = await host.iii.call<Operation>('compose::add', { ...project, workers: [WORKER], operation_id: id }, { timeoutMs: 600_000 })
  if (accepted?.status === 'failed') throw new Error(words(accepted.error?.message, 'It could not be added.'))
  const operation = words(accepted?.operation_id, id)
  const ended = async () => {
    const now = await host.iii.call<Operation>('compose::operation', { operation_id: operation }, { timeoutMs: ASK_MS })
    if (now?.status === 'failed' || now?.status === 'cancelled') throw new Error(words(now.last_event?.detail, 'It could not be added.'))
    return now?.status !== 'running'
  }
  await waitUntil(host, (changed) => composeOperations(host.iii)(operation, (event) => event.terminal && changed()), ended, {
    ms: GIVE_UP_MS,
    late: 'It is still being added after ten minutes. The Workers page shows how far it is.',
  })
}
