/**
 * A one-shot hand-off for "open the workers page, showing THIS worker".
 *
 * The workers page owns its filter state locally and takes no props, and the
 * palette attaches it as a workspace screen rather than navigating by hash, so
 * there is no route to carry a selection through. This is the smallest honest
 * contract instead: the caller leaves a term, the page takes it once, on mount
 * or, when it is open already, right away, and it is gone: a later visit opens
 * unfiltered.
 */

export interface PendingWorker {
  /** The worker's name, or a function id. */
  term: string
  /** When it isn't here, the page offers to add it. */
  add: boolean
}

let pending: PendingWorker | null = null
const listeners = new Set<() => void>()

/** Ask the workers page to open filtered to this worker (or function id). */
export function setPendingWorkerSearch(
  search: string,
  { add = false }: { add?: boolean } = {},
): void {
  const term = search.trim()
  pending = term ? { term, add } : null
  for (const listener of [...listeners]) listener()
}

/** Read and clear. Returns null when nothing asked for a selection. */
export function takePendingWorkerSearch(): PendingWorker | null {
  const taken = pending
  pending = null
  return taken
}

/** Told when a page that is open already is asked for a worker. */
export function onPendingWorkerSearch(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}
