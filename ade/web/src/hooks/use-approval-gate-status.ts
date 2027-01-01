import { useCallback, useEffect, useRef } from 'react'
import {
  isWorkerPresent,
  useWorkerPresence,
  type WorkerPresence,
} from './use-worker-presence'

/**
 * Presence probe for the standalone `approval-gate` worker. The gate owns the
 * `approval::*` functions; it is OPTIONAL — the console must run cleanly with or
 * without it. This hook answers a single question: "is `approval-gate`
 * connected right now?" so callers can gate the approval UI + RPC on it. Thin
 * wrapper over the generic worker-presence probe.
 *
 * Unlike `useHarnessStatus`, there is no install CTA: we never push the gate on
 * the operator.
 */

/** Engine worker name for the standalone approval-gate worker. */
const APPROVAL_GATE_WORKER_NAME = 'approval-gate'
/** Base id for the browser-local `engine::on-workers-changed` handler. */
const APPROVAL_GATE_WATCH_FN = 'ade::approval-gate-watch'

export type ApprovalGateStatus = WorkerPresence

/**
 * @param enabled - only run against the real backend; pass `false` for the
 *   mock/Storybook backend (treats the gate as present so the approval UI shows
 *   in isolation, matching the mock fixtures).
 */
export function useApprovalGateStatus(enabled: boolean): ApprovalGateStatus {
  return useWorkerPresence({
    workerName: APPROVAL_GATE_WORKER_NAME,
    watchFnId: APPROVAL_GATE_WATCH_FN,
    enabled,
  })
}

/**
 * Whether the approval-gate's `approval::*` functions are registered and safe to
 * call. False during the initial presence probe and while the gate is absent.
 */
export function isApprovalGateAvailable(status: ApprovalGateStatus): boolean {
  return isWorkerPresent(status)
}

/** Whether there is a gate: at once when that is known, else once it is. */
export type GateThere = () => boolean | Promise<boolean>

/**
 * For a message that has to know it. Kept where the chats are, not in a chat's
 * view: that one goes when another chat is opened, and the message still waits.
 */
export function useGateThere(status: ApprovalGateStatus): GateThere {
  const now = useRef(status)
  now.current = status
  const waiting = useRef(new Set<(there: boolean) => void>())
  useEffect(() => {
    if (status.loading) return
    for (const tell of waiting.current) tell(status.present)
    waiting.current.clear()
  }, [status])
  return useCallback(
    () =>
      now.current.loading
        ? new Promise((resolve) => waiting.current.add(resolve))
        : now.current.present,
    [],
  )
}
