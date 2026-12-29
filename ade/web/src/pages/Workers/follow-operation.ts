import {
  askTwice,
  isConnectionLost,
  onEngineReturned,
} from '@/lib/engine-return'
import type { ExtensionIii } from '@/types/injectable-ui'
import type { Accepted, OperationSnapshot } from './compose-api'

/** One `compose::on-operation-progress` event (iii-compose `ProgressEvent`). */
export type ProgressEvent = {
  sequence: number
  operation_id: string
  container?: string | null
  phase: string
  detail: string
  current?: number | null
  total?: number | null
  elapsed_ms?: number
  terminal: boolean
}

export type OperationBus = Pick<ExtensionIii, 'on' | 'observe' | 'browserId'>

/** The function iii-compose calls with each progress event of an operation. */
export const OPERATION_PROGRESS_FN = 'compose::on-operation-progress'

export type FollowOptions = {
  iii: OperationBus
  /** Submit the mutation under the id chosen here (`operation_id`). */
  start: (operationId: string) => Promise<Accepted>
  /** `compose::operation`: read once after the accept, and once at the end. */
  read: (operationId: string) => Promise<OperationSnapshot>
  /** The operation while it runs: the accept, then each progress event. */
  onProgress?: (snapshot: OperationSnapshot, operationId: string) => void
  /** Aborting disposes the observer and settles with `null`: the page went away. */
  signal?: AbortSignal
  /** Tests pin the id; the page lets this module choose one. */
  operationId?: string
}

/** A caller-selected compose operation id, chosen before submission. */
export function newOperationId(): string {
  return `compose:${crypto.randomUUID()}`
}

let handlerSeq = 0

/**
 * Follow a compose mutation by its pushed progress, never by polling: the
 * observer of `compose::on-operation-progress`, filtered on the operation id,
 * goes in BEFORE the mutation is submitted, under an id chosen here.
 * `compose::operation` is read exactly twice at most — once right after the
 * accept (an operation that finished before the observer became active is
 * settled there), and once when the terminal event arrives, for the
 * final status the event does not carry. Resolves with the final snapshot, or
 * `null` when aborted.
 */
export function followOperation({
  iii,
  start,
  read,
  onProgress,
  signal,
  operationId = newOperationId(),
}: FollowOptions): Promise<OperationSnapshot | null> {
  const handlerId = `iii::console::workers::operation::${++handlerSeq}`
  let id = operationId
  let current: OperationSnapshot = {
    operation_id: id,
    status: 'running',
    phase: 'accepted',
    completed: 0,
    total: 0,
    last_event: null,
  }
  let lastSequence = 0
  let settled = false
  let ending = false
  let offObserver: (() => void) | null = null
  let offHandler: (() => void) | null = null

  return new Promise<OperationSnapshot | null>((resolve, reject) => {
    const unbind = () => {
      try {
        offObserver?.()
      } catch {
        // already gone
      }
      try {
        offHandler?.()
      } catch {
        // already gone
      }
      offObserver = null
      offHandler = null
    }
    const settle = (outcome: OperationSnapshot | null, error?: unknown) => {
      if (settled) return
      settled = true
      offReturned()
      unbind()
      signal?.removeEventListener('abort', abort)
      if (error !== undefined) reject(error)
      else resolve(outcome)
    }
    const abort = () => settle(null)
    const bind = (operation: string) => {
      try {
        offObserver?.()
      } catch {
        // already gone
      }
      offObserver = iii.observe(
        {
          function_id: OPERATION_PROGRESS_FN,
          filters: { 'input.operation_id': { $eq: operation } },
        },
        `${handlerId}::${iii.browserId}`,
      )
    }
    /** The final status: the terminal event says only that it ended. */
    const finish = () => {
      if (ending || settled) return
      ending = true
      askTwice(() => read(id)).then(
        (snapshot) =>
          settle(
            snapshot.status === 'running'
              ? { ...current, status: 'failed' }
              : snapshot,
          ),
        (error: unknown) => settle(null, error),
      )
    }

    // Its last event may have come while the connection was gone. Then the
    // state is read once more, also when the start's own answer was lost.
    const look = () =>
      read(id).then((snapshot) => {
        // Also while the final read is still under way: this says the same.
        if (settled || snapshot.status === 'running') return
        ending = true
        settle(snapshot)
      })
    const offReturned = onEngineReturned(
      () => void look().catch(() => undefined),
    )

    if (signal?.aborted) {
      settle(null)
      return
    }
    signal?.addEventListener('abort', abort)

    offHandler = iii.on<ProgressEvent>(handlerId, (event) => {
      if (settled || event?.operation_id !== id) return
      if (typeof event.sequence === 'number') {
        if (event.sequence <= lastSequence) return
        lastSequence = event.sequence
      }
      current = {
        ...current,
        phase: event.phase,
        // Per-container events carry their own counters (a tree depth);
        // only the terminal one counts the operation.
        ...(event.terminal
          ? {
              completed: event.current ?? current.completed,
              total: event.total ?? current.total,
            }
          : {}),
        last_event: {
          detail: event.detail,
          container: event.container ?? null,
          phase: event.phase,
        },
      }
      if (event.terminal) finish()
      else onProgress?.(current, id)
    })
    bind(id)

    start(id).then(
      (accepted) => {
        if (settled) return
        // A daemon that ignores the caller's id runs the operation under its
        // own: follow that one instead.
        if (accepted.operation_id && accepted.operation_id !== id) {
          id = accepted.operation_id
          current = { ...current, operation_id: id }
          bind(id)
        }
        onProgress?.(current, id)
        // The catch-up read: an operation that ended before the observer was
        // active sends nothing more.
        read(id).then(
          (snapshot) => {
            if (settled || ending) return
            if (snapshot.status !== 'running') {
              ending = true
              settle(snapshot)
              return
            }
            // Newer than every event seen: it stands. Older: only its
            // operation-wide counters are news.
            const sequence = snapshot.last_sequence ?? 0
            if (sequence > lastSequence) {
              lastSequence = sequence
              current = snapshot
            } else {
              current = {
                ...current,
                completed: snapshot.completed,
                total: snapshot.total,
              }
            }
            onProgress?.(current, id)
          },
          // Events still arrive; only the catch-up is lost.
          () => {},
        )
      },
      (error: unknown) => {
        if (!isConnectionLost(error)) return settle(null, error)
        look().catch(() => settle(null, error))
      },
    )
  })
}
