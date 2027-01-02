/**
 * The engine's function list, asked for in small parts, and read whole once
 * for the whole tab.
 *
 * The whole list is 3 MB on an engine with 7,000 functions, and every other
 * answer on the connection waits behind it. So a page that opens asks for the
 * few functions it needs (`askEngineFunctions`), and only what shows every
 * function reads all of them, when it is opened: the `@` menu, the palette,
 * the allowlist in Settings. What opens with the console and needs them all
 * waits until the page has loaded (`whenFunctionsQuiet`): the Traces pane, and
 * a mention nobody seems to provide. Callers at the same time wait for one
 * answer, and that answer is kept until the list changes.
 *
 * Kept only while a change cannot go unnoticed: `engine::on-functions-changed`
 * must be observed before the list is asked for. So the first read waits until
 * the engine confirms the observer. Without it (rbac-proxy refuses it, a
 * connection is down) an answer is only kept for ten seconds. An event, or a
 * lost connection, drops the kept answer and the read in flight alike:
 * whoever asks next gets a list from after it.
 *
 * The event does not say what changed, and this tab causes it too, each time
 * a page registers its callbacks. So a listener asks again for its few
 * functions, never for the whole list.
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

/** Which functions to list. Set together, they all have to match. */
export interface EngineFunctionQuestion {
  /** The id starts with this. */
  prefix?: string
  /** The id or the description contains this. */
  search?: string
  /** Also what is tagged `internal`, and all of the engine's own. */
  include_internal?: boolean
}

interface ReadOptions {
  /** This caller's own limit; the others keep waiting. */
  timeoutMs?: number
}

const LIST_FN = 'engine::functions::list'
const EVERY_FUNCTION: EngineFunctionQuestion = { include_internal: true }
const CHANGED_FN = 'engine::on-functions-changed'
/** How long the first read waits for the observer before it goes ahead. */
export const OBSERVE_WAIT_MS = 3_000
/**
 * Listeners are told once the list has been quiet for this long: workers that
 * start together, and a page that opens, change it several times.
 */
export const SETTLE_MS = 1_500
/** ...and at the latest this long after a change, on a list never quiet. */
export const SETTLE_MAX_MS = 10_000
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
/** When the listeners have to be told of the first change they don't know. */
let tellBy: number | null = null
/** The last change, or the moment this tab started to hear of them. */
let changedAt = 0

function changed(): void {
  reads.clear()
  const now = Date.now()
  changedAt = now
  tellBy ??= now + SETTLE_MAX_MS
  clearTimeout(settleTimer)
  settleTimer = setTimeout(
    () => {
      tellBy = null
      for (const listener of [...listeners]) listener()
    },
    Math.min(SETTLE_MS, Math.max(0, tellBy - now)),
  )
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
  changedAt = Date.now()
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
function read(payload: EngineFunctionQuestion): Promise<EngineFunctionList> {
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
      return client.call<EngineFunctionList>(LIST_FN, { ...payload })
    }
    watching.missed = true
    const list = await client.call<EngineFunctionList>(LIST_FN, { ...payload })
    setTimeout(forget, UNOBSERVED_KEEP_MS)
    return list
  })()
  reads.set(key, answer)
  answer.catch(forget)
  return answer
}

/** The functions `question` names. Rejects when the read fails. */
export function askEngineFunctions(
  question: EngineFunctionQuestion,
  { timeoutMs }: ReadOptions = {},
): Promise<EngineFunctionList> {
  const answer = read(question)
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
 * Every function, the internal ones included. Megabytes on an engine with
 * many workers: only for what shows them all, once somebody opens it.
 */
export function readEngineFunctions(): Promise<EngineFunctionList> {
  return read(EVERY_FUNCTION)
}

/**
 * Before reading every function while the console may still be opening: waits
 * until the list has been quiet for `SETTLE_MS`. A page that loads registers
 * its callbacks one after another, and each time changes the list. So a quiet
 * list says that the pages are there, their own answers do not have to wait
 * behind this one, and it is not out of date right away.
 */
export async function whenFunctionsQuiet(): Promise<void> {
  await watchChanges(await getIiiClient()).decided
  const latest = Date.now() + SETTLE_MAX_MS
  // Somebody else may have asked meanwhile: then there is nothing to wait for.
  while (!reads.has(JSON.stringify(EVERY_FUNCTION))) {
    const wait = Math.min(changedAt + SETTLE_MS, latest) - Date.now()
    if (wait <= 0) break
    await new Promise((resolve) => setTimeout(resolve, wait))
  }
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
 * was down), once for changes in quick succession. A question asked from
 * there on is answered with the new list. Ask a small one: this tab's own
 * callbacks end up here too.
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
  tellBy = null
  changedAt = 0
}
