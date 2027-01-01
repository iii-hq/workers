import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import { useWorkersChanged } from './use-workers-changed'

/**
 * Generic presence probe for an OPTIONAL standalone engine worker. Answers a
 * single question — "is worker `workerName` connected right now?" — so callers
 * can gate worker-specific UI + RPC on it and never call a function that is
 * not registered.
 *
 * Presence is an `engine::workers::list` read on mount, read again on every
 * `engine::on-workers-changed` event, so the UI reacts the instant the worker
 * is added or removed — whether from the CLI (`iii call compose::add`) or
 * another surface.
 *
 * Each consumer MUST pass a unique `watchFnId` for its browser-local
 * `engine::on-workers-changed` handler.
 */

export interface WorkerPresence {
  /** Whether the worker is currently connected. */
  present: boolean
  /** Initial presence probe in flight. */
  loading: boolean
  /** The probe got no answer: `present` is false, and nobody knows. */
  failed?: boolean
}

/** Whether an `engine::workers::list` answer lists a worker named `name`. */
export function workerListed(response: unknown, name: string): boolean {
  const workers = (response as { workers?: unknown } | null)?.workers
  return (
    Array.isArray(workers) &&
    workers.some(
      (worker) => (worker as { name?: unknown } | null)?.name === name,
    )
  )
}

async function checkWorkerPresent(
  client: IiiClient,
  name: string,
): Promise<boolean> {
  return workerListed(await client.call('engine::workers::list', {}), name)
}

export interface UseWorkerPresenceOptions {
  /** Engine worker name to probe, e.g. `shell` or `approval-gate`. */
  workerName: string
  /** Unique base id for this probe's browser-local workers-changed handler. */
  watchFnId: string
  /**
   * Only run against the real backend; pass `false` for the mock/Storybook
   * backend (treats the worker as present so its UI shows in isolation).
   */
  enabled: boolean
}

export function useWorkerPresence({
  workerName,
  watchFnId,
  enabled,
}: UseWorkerPresenceOptions): WorkerPresence {
  const [present, setPresent] = useState<boolean>(!enabled)
  const [loading, setLoading] = useState<boolean>(enabled)
  const [failed, setFailed] = useState(false)

  // Overlapping reads can resolve out of order: a reply older than one
  // already applied is dropped so it never overwrites newer presence.
  const reads = useRef({ issued: 0, applied: 0 })
  const applyPresence = useCallback((seq: number, found: boolean | null) => {
    if (seq <= reads.current.applied) return
    reads.current.applied = seq
    setPresent(found === true)
    setFailed(found === null)
  }, [])

  // A re-read after a worker change keeps the last answer when it fails.
  const recheck = useCallback(() => {
    const seq = ++reads.current.issued
    void (async () => {
      try {
        const client = await getIiiClient()
        applyPresence(seq, await checkWorkerPresent(client, workerName))
      } catch {
        // keep the last known presence
      }
    })()
  }, [workerName, applyPresence])

  useWorkersChanged({ enabled, fnId: watchFnId, onChange: recheck })

  // Presence probe on mount; later changes arrive through the observer above.
  useEffect(() => {
    if (!enabled) {
      setLoading(false)
      setPresent(true)
      setFailed(false)
      return
    }
    let cancelled = false
    const seq = ++reads.current.issued
    void (async () => {
      try {
        const client = await getIiiClient()
        const found = await checkWorkerPresent(client, workerName)
        if (!cancelled) applyPresence(seq, found)
      } catch {
        if (!cancelled) applyPresence(seq, null)
      } finally {
        if (!cancelled) setLoading(false)
      }
    })()
    return () => {
      cancelled = true
    }
  }, [enabled, workerName, applyPresence])

  return useMemo(
    () => ({ present, loading, failed }),
    [present, loading, failed],
  )
}

/**
 * Whether the probed worker is connected and its functions safe to call.
 * False during the initial presence probe and while the worker is absent.
 */
export function isWorkerPresent(status: WorkerPresence): boolean {
  return status.present && !status.loading
}
