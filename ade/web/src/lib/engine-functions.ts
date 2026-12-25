/**
 * The engine's function list, read once for the whole tab.
 *
 * `engine::functions::list` is hundreds of kB on an engine with many workers,
 * and most of the console wants it: the chat's capabilities, the `@` menu,
 * the usage footer, the traces' hidden functions, the palette. They all read
 * it here. Callers at the same time wait for one answer, and that answer is
 * kept until the list changes.
 *
 * Kept only while a change cannot go unnoticed: `engine::on-functions-changed`
 * must be observed before the list is asked for. So the first read waits until
 * the engine confirms the observer. Without it (rbac-proxy refuses it, a
 * connection is down) an answer is only kept for ten seconds. An event, or a
 * lost connection, drops the kept answer and the read in flight alike:
 * whoever asks next gets a list from after it.
 *
 * To know whether a few functions are there right now, ask the engine with a
 * `prefix` instead: that answer is small (`onboarding/functions.ts`).
 */

import { getIiiClient, type IiiClient } from '@/lib/iii-client'

interface EngineFunctionRow {
  function_id?: unknown
  worker_name?: unknown
  description?: unknown
  metadata?: unknown
}

/** An `engine::functions::list` answer. Shared: never change it. */
interface EngineFunctionList {
  functions?: EngineFunctionRow[]
}

const LIST_FN = 'engine::functions::list'
const CHANGED_FN = 'engine::on-functions-changed'
/** How long the first read waits for the observer before it goes ahead. */
export const OBSERVE_WAIT_MS = 3_000
/** Workers that start together announce themselves in several events. */
export const SETTLE_MS = 300
/** How old an answer may get where nobody says that the list changed. */
export const UNOBSERVED_KEEP_MS = 10_000

interface Watch {
  client: IiiClient
  /** Changes reach this tab: an answer asked for now is kept until one. */
  observed: boolean
  /** Somebody may hold a list from before a change this tab did not hear of. */
  missed: boolean
  /** Resolves when the engine confirmed or refused the observer, or took too long. */
  decided: Promise<void>
}

let watch: Watch | null = null
/** By payload: the reads in flight and the answers still true. */
const reads = new Map<string, Promise<EngineFunctionList>>()
const listeners = new Set<() => void>()
let settleTimer: ReturnType<typeof setTimeout> | undefined

function changed(): void {
  reads.clear()
  clearTimeout(settleTimer)
  settleTimer = setTimeout(() => {
    for (const listener of [...listeners]) listener()
  }, SETTLE_MS)
}

function watchChanges(client: IiiClient): Watch {
  if (watch?.client === client) return watch
  // Another client is another connection: what the old one read is void.
  if (watch) reads.clear()
  let decide = () => {}
  const next: Watch = {
    client,
    observed: false,
    missed: false,
    decided: new Promise((resolve) => {
      decide = resolve
    }),
  }
  watch = next
  const timer = setTimeout(decide, OBSERVE_WAIT_MS)
  let connected = false
  /** A connection was lost, and nobody has been told since. */
  let lost = false
  let unobserve: (() => void) | undefined

  const setObserved = (observed: boolean) => {
    if (watch !== next || next.observed === observed) return
    next.observed = observed
    if (!observed) {
      next.missed = true
      reads.clear()
    } else if (next.missed) {
      next.missed = false
      changed()
    }
  }

  try {
    const handler = 'iii::console::functions-changed'
    client.on(handler, () => {
      if (watch === next) changed()
    })
    client.addConnectionStateListener((state) => {
      if (state === 'connected') {
        connected = true
        // A new observer per connection: the SDK does not say when it has
        // renewed an old one, and calls made before that go unnoticed.
        unobserve = client.observe(
          { function_id: CHANGED_FN, capture: [] },
          `${handler}::${client.browserId}`,
          undefined,
          (observer) => {
            setObserved(observer === 'active')
            if (observer === 'active' || observer === 'error') {
              // Refused again: nobody will say what changed meanwhile.
              if (observer === 'error' && lost && watch === next) changed()
              lost = false
              clearTimeout(timer)
              decide()
            }
          },
        )
      } else if (connected) {
        connected = false
        lost = true
        unobserve?.()
        setObserved(false)
        // Asked on the lost connection: nobody else should wait for those.
        if (watch === next) reads.clear()
      }
    })
  } catch {
    // A client that cannot observe: every answer is for those who wait for it.
    clearTimeout(timer)
    decide()
  }
  return next
}

/** The one read of `payload`: joined when in flight, reused while it is kept. */
function read(payload: Record<string, unknown>): Promise<EngineFunctionList> {
  const key = JSON.stringify(payload)
  const known = reads.get(key)
  if (known) return known
  const forget = () => {
    if (reads.get(key) === answer) reads.delete(key)
  }
  const answer = (async () => {
    const client = await getIiiClient()
    const watching = watchChanges(client)
    await watching.decided
    if (watching.observed) {
      return client.call<EngineFunctionList>(LIST_FN, payload)
    }
    watching.missed = true
    const list = await client.call<EngineFunctionList>(LIST_FN, payload)
    setTimeout(forget, UNOBSERVED_KEEP_MS)
    return list
  })()
  reads.set(key, answer)
  answer.catch(forget)
  return answer
}

/** Every function, the internal ones included. Rejects when the read fails. */
export function readEngineFunctions({
  timeoutMs,
}: {
  /** This caller's own limit; the others keep waiting. */
  timeoutMs?: number
} = {}): Promise<EngineFunctionList> {
  const answer = read({ include_internal: true })
  if (timeoutMs === undefined) return answer
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      // The answer may never come: the next caller asks again.
      for (const [key, known] of reads) {
        if (known === answer) reads.delete(key)
      }
      reject(new Error(`${LIST_FN} timed out after ${timeoutMs} ms`))
    }, timeoutMs)
    answer.then(resolve, reject).finally(() => clearTimeout(timer))
  })
}

/**
 * Drop what is kept: whoever just installed a worker knows that the list
 * changed, also where the engine tells this tab nothing.
 */
export function forgetEngineFunctions(): void {
  reads.clear()
}

function isInternal(row: EngineFunctionRow): boolean {
  return (row.metadata as { internal?: unknown } | null)?.internal === true
}

/**
 * The functions the engine lists by default, without the internal ones.
 *
 * The same rows as asking without `include_internal`, taken from the list
 * above. The engine leaves out what is tagged `internal`, and its own
 * `engine::` functions but for a few it names itself. Which ones is its to
 * say and differs between versions, so those few rows are asked for.
 */
export async function readListedFunctions(): Promise<EngineFunctionList> {
  const [all, engine] = await Promise.all([
    readEngineFunctions(),
    read({ prefix: 'engine::' }),
  ])
  if (!Array.isArray(all?.functions)) return all
  const own = new Set(
    Array.isArray(engine?.functions)
      ? engine.functions.map((row) => row?.function_id)
      : [],
  )
  return {
    functions: all.functions.filter((row) => {
      const id = row?.function_id
      return typeof id === 'string' && id.startsWith('engine::')
        ? own.has(id)
        : row && !isInternal(row)
    }),
  }
}

/**
 * Call `listener` after the list changed (or may have, while the connection
 * was down), once for changes in quick succession. A read from there on
 * answers with the new list, one read for all listeners.
 */
export function onEngineFunctionsChanged(listener: () => void): () => void {
  listeners.add(listener)
  void getIiiClient().then(watchChanges, () => {
    // No engine yet: the next read starts watching.
  })
  return () => {
    listeners.delete(listener)
  }
}

export function resetEngineFunctionsForTests(): void {
  watch = null
  reads.clear()
  listeners.clear()
  clearTimeout(settleTimer)
}
