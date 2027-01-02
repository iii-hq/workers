import { useCallback, useEffect, useRef, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { askAgainAfter, workerListed } from './use-worker-presence'
import { useWorkersChanged } from './use-workers-changed'

/** Engine worker name for the standalone approval-gate worker. */
const APPROVAL_GATE_WORKER_NAME = 'approval-gate'
/** Base id for the browser-local `engine::on-workers-changed` handler. */
const APPROVAL_GATE_WATCH_FN = 'ade::approval-gate-watch'

/** While the workers change all the time, an answer this young still counts. */
const FRESH_MS = 10_000
/** 17 seconds without an answer. */
const TRIES_BEFORE_UNSURE = 2

export interface ApprovalGateStatus {
  /** Whether the gate is connected, as the engine last said. */
  present: boolean
  /** The engine has neither answered nor failed yet. */
  loading: boolean
  /** Nobody knows right now: there is no answer yet, or none any more. */
  unsure: boolean
}

/**
 * Whether the standalone `approval-gate` worker is connected right now, so
 * that callers can gate the approval UI + RPC on it. It owns the `approval::*`
 * functions and is OPTIONAL: the console must run cleanly with or without it.
 *
 * Unlike the other workers' presence (`useWorkerPresence`), which is asked for
 * once, this keeps asking: on a busy engine one lost answer would otherwise
 * look like an engine without a gate, and the chat would not say whether it
 * asks.
 *
 * @param enabled - only run against the real backend; pass `false` for the
 *   mock/Storybook backend (treats the gate as present so the approval UI shows
 *   in isolation, matching the mock fixtures).
 */
export function useApprovalGateStatus(enabled: boolean): ApprovalGateStatus {
  const [status, setStatus] = useState<ApprovalGateStatus>({
    present: !enabled,
    loading: enabled,
    unsure: enabled,
  })
  const changedRef = useRef<() => void>(() => {})
  useWorkersChanged({
    enabled,
    fnId: APPROVAL_GATE_WATCH_FN,
    onChange: () => changedRef.current(),
  })

  useEffect(() => {
    if (!enabled) return
    let stopped = false
    let timer: ReturnType<typeof setTimeout> | undefined
    let issued = 0
    let applied = 0
    /** The question asked when the workers last changed: an answer to it, or to
        a later one, is how things are. */
    let since = 1
    let waiting = false

    const answered = (seq: number, askedAt: number, present: boolean) => {
      // Answers can come out of order: an older one says nothing new.
      if (stopped || seq <= applied) return
      applied = seq
      const settles = seq >= since
      const isFresh = settles || Date.now() - askedAt <= FRESH_MS
      setStatus((before) => ({
        present,
        // Not ended by a "none": a worker is connected a moment before it has
        // its name, so the gate may be there all the same.
        loading: before.loading && !present,
        unsure: isFresh ? false : before.unsure,
      }))
      if (settles) {
        waiting = false
        clearTimeout(timer)
      } else if (isFresh) askAgain(0)
    }
    const ask = () => {
      const seq = ++issued
      const askedAt = Date.now()
      getIiiClient()
        .then((client) => client.call('engine::workers::list', {}))
        .then((answer) =>
          answered(
            seq,
            askedAt,
            workerListed(answer, APPROVAL_GATE_WORKER_NAME),
          ),
        )
        .catch(() => {})
        .then(() => {
          // The end of the first question ends it too, whatever came of it: an
          // engine that can't say it counts as one without a gate until it can,
          // or a chat there could never send. One that repeats it doesn't.
          if (stopped || seq > 1) return
          setStatus((before) =>
            before.loading ? { ...before, loading: false } : before,
          )
        })
    }
    const askAgain = (tries: number) => {
      waiting = true
      clearTimeout(timer)
      timer = setTimeout(() => {
        // A gate that was there is taken for gone less quickly: the workers
        // change often, and a busy engine is slow to answer.
        setStatus((before) => ({
          ...before,
          unsure:
            before.unsure || !before.present || tries >= TRIES_BEFORE_UNSURE,
        }))
        ask()
        askAgain(tries + 1)
      }, askAgainAfter(tries))
    }
    changedRef.current = () => {
      since = issued + 1
      ask()
      if (!waiting) askAgain(0)
    }
    ask()
    askAgain(0)
    return () => {
      stopped = true
      clearTimeout(timer)
      changedRef.current = () => {}
    }
  }, [enabled])

  return status
}

/**
 * Whether the approval-gate's `approval::*` functions are registered and safe to
 * call. False until the engine has answered and while the gate is absent.
 */
export function isApprovalGateAvailable(status: ApprovalGateStatus): boolean {
  return status.present && !status.loading
}

/** Whether there is a gate: at once when that is known, else once it is. */
export type GateThere = () => boolean | Promise<boolean>

/**
 * For a message that has to know it. Kept where the chats are, not in a chat's
 * view: that one goes when another chat is opened, and the message still waits.
 */
export function useGateThere(
  status: Pick<ApprovalGateStatus, 'present' | 'loading'>,
): GateThere {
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
