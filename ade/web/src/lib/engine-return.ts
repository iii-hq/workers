/**
 * Coming back after a break in the connection.
 *
 * iii delivers a call to an observer once: what happened while this page was
 * away reached nobody here. A page that is loaded again reads everything
 * anew. One that stays has to do that itself: whoever keeps something the
 * engine said, and learns of changes only through an observer, reads it again
 * in `onEngineReturned`.
 */

const listeners = new Set<() => void>()

/** Run `listener` each time the page stays after a break. Returns its removal. */
export function onEngineReturned(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** The same engine answers again and the page stays (`EngineDisconnectOverlay`). */
export function engineReturned(): void {
  for (const listener of [...listeners]) {
    try {
      listener()
    } catch (error) {
      // One reader's failure must not leave the others with old data.
      console.error('[engine] reading again after a break failed', error)
    }
  }
}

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
 * Whether the browser would ask before it leaves this page: a pane, a
 * settings form or a worker's page has unsaved work. Reading again could
 * overwrite it, and a worker's page that opens anew would lose it. The same
 * listeners answer that answer the browser.
 */
export function hasUnsavedWork(): boolean {
  const leaving = new Event('beforeunload', { cancelable: true })
  return !window.dispatchEvent(leaving)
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
