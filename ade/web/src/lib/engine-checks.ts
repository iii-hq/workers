/**
 * Whether the engines in the list answer.
 *
 * A page is connected to one engine only, so what it knows of the others
 * comes from a check (`checkEngine`), not from a standing connection. A check
 * opens a connection of its own and shows for a moment as a worker on that
 * engine, so it runs when somebody looks and never on a timer.
 */

import { useSyncExternalStore } from 'react'
import {
  type CloudComputer,
  cloud,
  computerGone,
  computerStateLabel,
} from './cloud'
import { markComputerGone } from './cloud-gone'
import {
  checkEngine,
  cloudMessage,
  ENGINE_CHECK_TIMEOUT_MS,
} from './engine-switch'
import {
  type EngineChoice,
  HOME_ENGINE_ID,
  loadSavedEngines,
  mixedContentError,
  noteGivenName,
  type SavedEngine,
} from './engines'

export interface EngineProblem {
  phase: /** The browser doesn't open it from this page. */
    | 'insecure'
    | 'unreachable'
    /** It took the connection and ended it: often the access token. */
    | 'closed'
    | 'refused'
    /** Its iii Cloud computer was deleted there. */
    | 'gone'
    /** Its iii Cloud computer failed. */
    | 'broken'
    /** iii Cloud didn't say. */
    | 'unknown'
  message: string
}

export type EngineStatus =
  /** `before`: what an earlier check found wrong, until this one is done. */
  | { phase: 'checking'; before?: EngineProblem }
  | { phase: 'reachable' }
  | EngineProblem
  /** An iii Cloud computer that isn't up: "Stopped", "Starting". */
  | { phase: 'down'; label: string }

interface Entry {
  status: EngineStatus
  /** What was checked: an edited engine is checked anew. */
  target: string
  at: number
  signal?: AbortSignal
  /** It has its turn: leaving the page no longer drops it. */
  running?: boolean
  /** Settles with the check. */
  done?: Promise<void>
}

/** Checks open at the same time. */
export const CHECKS_AT_ONCE = 4
/** An answer this fresh is not asked for again by a look at the page. */
export const CHECK_AGAIN_AFTER_MS = 15_000

let entries: ReadonlyMap<string, Entry> = new Map()
const listeners = new Set<() => void>()

function put(id: string, entry: Entry | null): void {
  const next = new Map(entries)
  if (entry) next.set(id, entry)
  else next.delete(id)
  entries = next
  for (const listener of [...listeners]) listener()
}

function target(saved: SavedEngine | undefined): string {
  return saved
    ? JSON.stringify([saved.url, saved.token, saved.namespace, saved.cloud])
    : HOME_ENGINE_ID
}

/** What is known of an engine; `undefined` when it wasn't checked as it is. */
export function engineStatus(
  choice: Pick<EngineChoice, 'id' | 'saved'>,
): EngineStatus | undefined {
  const entry = entries.get(choice.id)
  return entry?.target === target(choice.saved) ? entry.status : undefined
}

/** `engineStatus`, live. */
export function useEngineStatus(): typeof engineStatus {
  useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => entries,
    () => entries,
  )
  return engineStatus
}

let open = 0
const queue: (() => void)[] = []

/** Runs `work` once fewer than `CHECKS_AT_ONCE` others do. */
async function inTurn(work: () => Promise<void>): Promise<void> {
  if (open < CHECKS_AT_ONCE) open++
  // Whoever is done hands its place over.
  else await new Promise<void>((resolve) => queue.push(resolve))
  try {
    await work()
  } finally {
    const next = queue.shift()
    if (next) next()
    else open--
  }
}

/** iii Cloud's word on a computer; a slow one is no word. */
function readComputer(
  ref: NonNullable<SavedEngine['cloud']>,
): Promise<CloudComputer> {
  const limit = new AbortController()
  return new Promise((resolve, reject) => {
    const clock = setTimeout(() => {
      reject(new Error('late'))
      // A request nobody waits for doesn't count against the next ones.
      limit.abort()
    }, ENGINE_CHECK_TIMEOUT_MS)
    cloud
      .computer(ref.team, ref.computer, limit.signal)
      .then(resolve, reject)
      .finally(() => clearTimeout(clock))
  })
}

async function look(choice: EngineChoice): Promise<EngineStatus> {
  // One limit for iii Cloud and the engine together.
  const until = Date.now() + ENGINE_CHECK_TIMEOUT_MS
  const ref = choice.saved?.cloud
  if (ref) {
    let computer: CloudComputer
    try {
      computer = await readComputer(ref)
    } catch (error) {
      if (computerGone(error)) {
        markComputerGone(choice.id)
        return {
          phase: 'gone',
          message: `${choice.name} was deleted in iii Cloud.`,
        }
      }
      return { phase: 'unknown', message: cloudMessage(error) }
    }
    if (computer.state === 'failed') {
      return {
        phase: 'broken',
        message: computer.failure?.message ?? 'iii Cloud says it failed.',
      }
    }
    if (computer.state !== 'running') {
      return { phase: 'down', label: computerStateLabel(computer) }
    }
  }
  const result = await checkEngine(
    choice.saved ?? HOME_ENGINE_ID,
    Math.max(1, until - Date.now()),
    { withName: true },
  )
  if (result.ok && result.name !== undefined && stillListed(choice))
    noteGivenName(choice.id, result.name)
  return result.ok
    ? { phase: 'reachable' }
    : { phase: result.reason, message: result.message }
}

/** Whether the engine is still in the list as it was, and switched on. */
function stillListed(choice: EngineChoice): boolean {
  if (!choice.saved) return true
  const now = loadSavedEngines().find((e) => e.id === choice.id)
  return now !== undefined && !now.off && target(now) === target(choice.saved)
}

/** What to do about an engine that was checked before. */
export type CheckAgain =
  /** Leave it: only what was never checked as it is now. */
  | 'never'
  /** Check it once the answer is `CHECK_AGAIN_AFTER_MS` old. */
  | 'later'
  | 'now'

/**
 * Check these engines, a few at a time; resolves when all of them are done.
 * One that is switched off is left alone and what was known of it goes.
 * `signal` drops the checks that haven't started when the person leaves.
 */
export async function checkEngines(
  choices: readonly EngineChoice[],
  {
    again = 'later',
    signal,
  }: { again?: CheckAgain; signal?: AbortSignal } = {},
): Promise<void> {
  await Promise.all(choices.map((choice) => checkOne(choice, again, signal)))
}

function checkOne(
  choice: EngineChoice,
  again: CheckAgain,
  signal: AbortSignal | undefined,
): Promise<void> | undefined {
  const checked = target(choice.saved)
  const last = entries.get(choice.id)
  if (choice.saved?.off) {
    if (last) put(choice.id, null)
    return
  }
  const before = last?.target === checked ? last : undefined
  if (before?.status.phase === 'checking') {
    // One that was dropped before its turn is started again.
    if (before.running || !before.signal?.aborted) return before.done
  } else if (before) {
    if (again === 'never') return
    if (again === 'later' && Date.now() - before.at < CHECK_AGAIN_AFTER_MS)
      return
  }
  // Known without a connection, so it never says "Checking…".
  const insecure =
    choice.saved && !choice.saved.cloud
      ? mixedContentError(choice.saved.url)
      : null
  if (insecure) {
    put(choice.id, {
      status: { phase: 'insecure', message: insecure },
      target: checked,
      at: Date.now(),
    })
    return
  }
  const known = before?.status
  const problem =
    known?.phase === 'checking'
      ? known.before
      : known && 'message' in known
        ? known
        : undefined
  const mine: Entry = {
    status: {
      phase: 'checking',
      ...(problem ? { before: problem } : {}),
    },
    target: checked,
    at: Date.now(),
    signal,
  }
  put(choice.id, mine)
  mine.done = inTurn(async () => {
    // A newer check, or an edit, has taken over.
    if (entries.get(choice.id) !== mine) return
    if (signal?.aborted || !stillListed(choice)) {
      put(choice.id, null)
      return
    }
    mine.running = true
    const status = await look(choice)
    if (entries.get(choice.id) !== mine) return
    put(choice.id, { status, target: checked, at: Date.now() })
  })
  return mine.done
}

/** Test seam. */
export function __resetChecksForTests() {
  entries = new Map()
  queue.length = 0
  open = 0
}
