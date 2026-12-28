import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { QueuedMessagePreview } from '@/lib/backend/types'
import { heldRows, orderAfterRead } from './held-queue'

/** How often an idle chat asks for a queue it cannot read, before it waits
 *  for the harness to ring or the connection to come back. */
const IDLE_TRIES = 5

export interface HeldQueueOptions {
  conversationId: string
  /** The turn runs, as the chat shows it. */
  running: boolean
  /** Stopped here, and the harness has not ended the turn yet. */
  stopping: boolean
  /** There is a queue to ask for, and somebody who may resume it. */
  readable: boolean
  resumeQueued?: (conversationId: string) => Promise<number>
  removeQueued?: (conversationId: string, id: string) => Promise<boolean>
  warn: (text: string) => void
}

/**
 * What the chat knows of the harness's queue. While a turn runs that is every
 * row; an idle chat keeps the ones the harness holds. When a turn ends, the
 * queue is read before the drafts of this tab count as sent (`settled`),
 * since the turn may have ended with a restart that held them.
 */
export function useHeldQueue({
  conversationId,
  running,
  stopping,
  readable,
  resumeQueued,
  removeQueued,
  warn,
}: HeldQueueOptions) {
  const [rows, setRows] = useState<QueuedMessagePreview[]>([])
  const [idleRead, setIdleRead] = useState(false)
  const [resuming, setResuming] = useState(false)
  const [reading, setReading] = useState(1)
  const [order, setOrder] = useState<readonly string[]>([])
  const latest = useRef({ conversationId, running, warn })
  latest.current = { conversationId, running, warn }

  // biome-ignore lint/correctness/useExhaustiveDependencies: reset on id change only
  useEffect(() => {
    setRows([])
    setIdleRead(false)
    setResuming(false)
    setOrder([])
  }, [conversationId])
  useEffect(() => {
    if (running) setIdleRead(false)
    else setRows((current) => heldRows(current))
  }, [running])

  const held = useMemo(
    () => new Set(rows.filter((row) => row.held).map((row) => row.id)),
    [rows],
  )
  const heldRef = useRef(held)
  heldRef.current = held

  /** Held when they were last read. One that is gone since was sent or taken out
   *  somewhere else, and only the transcript knows which. */
  const lastHeld = useRef(new Set<string>())
  useEffect(() => {
    for (const row of rows) {
      if (row.held) lastHeld.current.add(row.id)
      else lastHeld.current.delete(row.id)
    }
  }, [rows])

  const onRead = useCallback((read: QueuedMessagePreview[]) => {
    setOrder((current) => orderAfterRead(current, read))
    setRows((shown) => (latest.current.running ? read : heldRows(read, shown)))
    if (!latest.current.running) setIdleRead(true)
  }, [])
  /** Whether to stop asking after this many failures. Nothing counts as sent
   *  then: a harness that is slow to come back may hold it. A message that
   *  did go out leaves the strip when the chat shows it. */
  const givesUp = useCallback(
    (failures: number) => !latest.current.running && failures >= IDLE_TRIES,
    [],
  )

  /** `removeQueued`, and out of `rows` too: with an older harness, taking a message
   *  out rings nobody, and an idle chat would show it until the next turn. */
  const takeOut = useMemo(
    () =>
      removeQueued &&
      (async (from: string, id: string) => {
        const removed = await removeQueued(from, id)
        if (removed) setRows((shown) => shown.filter((row) => row.id !== id))
        return removed
      }),
    [removeQueued],
  )

  const resume = useCallback(async () => {
    if (!resumeQueued) return
    setResuming(true)
    const failed = await resumeQueued(conversationId).then(
      () => false,
      () => true,
    )
    if (latest.current.conversationId !== conversationId) return
    if (failed) {
      latest.current.warn('could not resume your queued messages')
    } else {
      // Released here: gone means sent.
      lastHeld.current.clear()
    }
    // What was released can be held again by now: nothing counts as sent
    // before the queue is read.
    setIdleRead(false)
    setReading((count) => count + 1)
    setResuming(false)
  }, [resumeQueued, conversationId])

  return {
    rows,
    setRows,
    held,
    isHeld: useCallback((id: string) => heldRef.current.has(id), []),
    wasHeld: useCallback((id: string) => lastHeld.current.has(id), []),
    order,
    takeOut,
    /** 0: do not read the queue. A new number: read it again. */
    reads: running || (readable && !stopping) ? reading : 0,
    onRead,
    givesUp,
    settled: !running && !resuming && (idleRead || stopping || !readable),
    resume: resumeQueued && resume,
    resuming,
  }
}
