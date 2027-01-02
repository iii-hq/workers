/**
 * Coming back after a break in the connection.
 *
 * iii delivers a call to an observer once: what happened while this page was
 * away reached nobody here. A page that is loaded again reads everything
 * anew. One that stays has to do that itself: whoever keeps something the
 * engine said, and learns of changes only through an observer, reads it again
 * in `onEngineReturned`.
 */

import { errorCode } from '@iii-dev/console-ui/format'
import { useSyncExternalStore } from 'react'

type Listener = (briefly: boolean) => void

const listeners = new Set<Listener>()

/**
 * Run `listener` each time the page stays after a break. `briefly`: the
 * connection was gone for less than a second and the page awake, so little
 * can be missing. Returns the listener's removal.
 */
export function onEngineReturned(listener: Listener): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** The same engine answers again and the page stays (`EngineDisconnectOverlay`). */
export function engineReturned(briefly = false): void {
  for (const listener of [...listeners]) {
    try {
      listener(briefly)
    } catch (error) {
      // One reader's failure must not leave the others with old data.
      console.error('[engine] reading again after a break failed', error)
    }
  }
}

/** The connection has been gone for a second or more, or the engine behind it
 *  doesn't answer (`EngineDisconnectOverlay`). */
let gone = false
let breaks = 0
const goneListeners = new Set<() => void>()

export function setConnectionGone(isGone: boolean): void {
  if (gone === isGone) return
  gone = isGone
  if (isGone) breaks += 1
  for (const listener of [...goneListeners]) {
    try {
      listener()
    } catch (error) {
      // A worker's page may listen, too: it must not keep the page from coming back.
      console.error('[engine] telling of the connection failed', error)
    }
  }
}

export const isConnectionGone = () => gone

/** How often it has been gone: whether it broke off while something went on. */
export const connectionBreaks = () => breaks

/** Run `listener` whenever `isConnectionGone` changes. */
export const watchConnectionGone = (listener: () => void) => {
  goneListeners.add(listener)
  return () => {
    goneListeners.delete(listener)
  }
}

export const useConnectionGone = () =>
  useSyncExternalStore(watchConnectionGone, isConnectionGone, () => false)

/**
 * What a call made without a connection rejects with. The SDK would keep it
 * and send it on return: a click on Delete, minutes later.
 */
export function notConnectedError(): Error {
  return Object.assign(
    new Error('There is no connection right now, so nothing was done.'),
    { code: 'NOT_CONNECTED' },
  )
}

/** The call was never made, so it can be made again without a second thought. */
export const isNotConnected = (error: unknown): boolean =>
  (error as { code?: unknown } | null)?.code === 'NOT_CONNECTED'

/**
 * `ask`, and again after each break that kept it from going out. For what may
 * happen late without harm. Where nobody watches the connection, every try
 * waits a few seconds for it by itself.
 */
export async function askOnReturn<T>(ask: () => Promise<T>): Promise<T> {
  for (;;) {
    try {
      return await ask()
    } catch (error) {
      if (!isNotConnected(error)) throw error
      if (!gone) continue
      await new Promise<void>((resolve) => {
        const off = watchConnectionGone(() => {
          if (gone) return
          off()
          resolve()
        })
      })
    }
  }
}

/** The `code` of a stream's end when only the answer to the send was lost. */
export const CONNECTION_LOST = 'connection_lost'

/** What a call rejects with whose answer went to the lost connection. */
export function connectionLostError(): Error {
  return Object.assign(
    new Error('The connection was lost before the answer came.'),
    // For callers it is what it always was, only sooner.
    { code: 'TIMEOUT', connectionLost: true },
  )
}

/** The call may have arrived: only its answer is known to be lost. */
export function isConnectionLost(error: unknown): boolean {
  return (error as { connectionLost?: unknown } | null)?.connectionLost === true
}

/**
 * `ask`, and once more when its answer went to the lost connection. For
 * reads, and for what may happen twice without harm.
 */
export async function askTwice<T>(ask: () => Promise<T>): Promise<T> {
  try {
    return await ask()
  } catch (error) {
    if (!isConnectionLost(error)) throw error
    return ask()
  }
}

/** A missed final event leaves nobody to ask again if the first read fails. */
export function readOnReturn<T>(
  read: () => Promise<T>,
  accept: (value: T) => void,
  fail?: (error: unknown) => void,
): () => void {
  let cancel = () => {}
  const off = onEngineReturned(() => {
    cancel()
    let stopped = false
    let timer: ReturnType<typeof setTimeout> | undefined
    cancel = () => {
      stopped = true
      clearTimeout(timer)
    }
    const attempt = async (delay: number) => {
      let value: T
      try {
        value = await read()
      } catch (error) {
        if (stopped || gone) return
        const code = errorCode(error)
        const retry = !code || code === 'TIMEOUT' || isNotConnected(error)
        if (!retry || delay > 4_000) fail?.(error)
        else timer = setTimeout(() => void attempt(delay * 2), delay)
        return
      }
      if (!stopped) accept(value)
    }
    if (!gone) void attempt(1_000)
  })
  const offGone = watchConnectionGone(() => {
    if (gone) cancel()
  })
  return () => {
    off()
    offGone()
    cancel()
  }
}

/**
 * Whether the browser would ask before it leaves this page: a pane, a
 * settings form or a worker's page has unsaved work. Reading again could
 * overwrite it, and a worker's page that opens anew would lose it. The same
 * listeners answer that answer the browser.
 */
export function hasUnsavedWork(): boolean {
  const leaving = new Event('beforeunload', { cancelable: true })
  return !window.dispatchEvent(leaving)
}

const SAVED_AGAIN_MS = 5_000
const waiting = new Set<() => void>()

/** Run `read` now, or as soon as nothing is unsaved that it could overwrite. */
export function onceSaved(read: () => void): void {
  if (waiting.has(read)) return
  const attempt = () => {
    if (hasUnsavedWork()) {
      waiting.add(read)
      setTimeout(attempt, SAVED_AGAIN_MS)
      return
    }
    waiting.delete(read)
    read()
  }
  attempt()
}

/** The ids of the ADE's own workers in an `engine::workers::list` answer. */
export function adeWorkerIds(response: unknown): ReadonlySet<string> {
  const ids = new Set<string>()
  const workers = (response as { workers?: unknown } | null)?.workers
  if (!Array.isArray(workers)) return ids
  for (const worker of workers) {
    const { id, name } = (worker ?? {}) as { id?: unknown; name?: unknown }
    if (name === 'ade' && typeof id === 'string') ids.add(id)
  }
  return ids
}

/**
 * Whether neither the engine nor the ADE was started anew between two lists.
 * The engine gives every connection a new random id, so an ADE that still has
 * its old one has been connected to the same engine all along, and still
 * serves the version this page came from. Anything else, a list without an
 * ADE included, is not certain.
 */
export function nothingRestarted(
  before: ReadonlySet<string>,
  now: ReadonlySet<string>,
): boolean {
  return before.size > 0 && [...before].every((id) => now.has(id))
}
