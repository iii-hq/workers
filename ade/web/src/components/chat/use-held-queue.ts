import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { QueuedMessagePreview } from '@/lib/backend/types'
import { heldRows, orderAfterRead } from './held-queue'

/** The connection went before the answer came: what was asked for may have
 *  happened. */
const answerLost = (error: unknown) =>
  (error as { code?: unknown } | null)?.code === 'TIMEOUT'

/** How often an idle chat asks for a queue it cannot read, before it waits
 *  for the harness to ring or the connection to come back. */
const IDLE_TRIES = 5

export interface HeldQueueOptions {
  conversationId: string
  /** The turn runs, as the chat shows it. */
  running: boolean
  /** Stopped here with an older harness, which has not ended the turn yet. */
  stopping: boolean
  /** A Stop that holds the queue is out: what is read now is from before it. */
  holding: boolean
  /** Messages whose send has not answered yet, a new set at each change. */
  pending: ReadonlySet<string>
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
  holding,
  pending,
  readable,
  resumeQueued,
  removeQueued,
  warn,
}: HeldQueueOptions) {
  const [rows, setRows] = useState<QueuedMessagePreview[]>([])
  // The messages on their way when the idle queue was last read. One that has
  // arrived since is not in that reading.
  const [readWith, setReadWith] = useState<ReadonlySet<string> | null>(null)
  const [resuming, setResuming] = useState(false)
  const [reading, setReading] = useState(1)
  const [order, setOrder] = useState<readonly string[]>([])
  const latest = useRef({ conversationId, running, pending, warn })
  latest.current = { conversationId, running, pending, warn }

  // biome-ignore lint/correctness/useExhaustiveDependencies: reset on id change only
  useEffect(() => {
    setRows([])
    setReadWith(null)
    setResuming(false)
    setOrder([])
  }, [conversationId])
  // biome-ignore lint/correctness/useExhaustiveDependencies: `holding` as it was when the turn ended
  useEffect(() => {
    if (running) setReadWith(null)
    else setRows((current) => heldRows(current, holding ? current : []))
  }, [running])
  const readFor = useRef(pending)
  useEffect(() => {
    if (readFor.current === pending) return
    readFor.current = pending
    if (!latest.current.running) setReading((count) => count + 1)
  }, [pending])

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
    if (!latest.current.running) setReadWith(latest.current.pending)
  }, [])
  /** Whether to stop asking after this many failures. Nothing counts as sent
   *  then: a harness that is slow to come back may hold it. A message that
   *  did go out leaves the strip when the chat shows it. */
  const givesUp = useCallback(
    (failures: number) => !latest.current.running && failures >= IDLE_TRIES,
    [],
  )

  /** A message is out of the queue. With an older harness, taking one out
   *  rings nobody, and a read from before it would bring it back: the queue is read
   *  again. */
  const drop = useCallback((id: string) => {
    setRows((shown) => shown.filter((row) => row.id !== id))
    setReading((count) => count + 1)
  }, [])
  /** `removeQueued`, and out of `rows` too. */
  const takeOut = useMemo(
    () =>
      removeQueued &&
      (async (from: string, id: string) => {
        const removed = await removeQueued(from, id)
        if (removed) drop(id)
        return removed
      }),
    [removeQueued, drop],
  )

  /** Runs `release`, which may let the held messages go, and reads the queue
   *  again. What `release` throws is said, unless the chat was left, or only
   *  the answer was lost: then the chat shows what became of it. */
  const releasing = useCallback(
    async (
      release: () => Promise<unknown>,
      said: (error: unknown) => string,
    ) => {
      setResuming(true)
      const failed = await release().then(
        () => null,
        (error: unknown) => (answerLost(error) ? null : said(error)),
      )
      if (latest.current.conversationId !== conversationId) return
      if (failed) latest.current.warn(failed)
      // Released here: gone means sent.
      else lastHeld.current.clear()
      // What was released can be held again by now: nothing counts as sent
      // before the queue is read.
      setReadWith(null)
      setReading((count) => count + 1)
      setResuming(false)
    },
    [conversationId],
  )
  const resume = useCallback(async () => {
    if (!resumeQueued) return
    await releasing(
      () => resumeQueued(conversationId),
      () => 'could not resume your queued messages',
    )
  }, [resumeQueued, releasing, conversationId])

  return {
    rows,
    setRows,
    drop,
    held,
    isHeld: useCallback((id: string) => heldRef.current.has(id), []),
    wasHeld: useCallback((id: string) => lastHeld.current.has(id), []),
    order,
    takeOut,
    /** 0: do not read the queue. A new number: read it again. */
    reads: running || (readable && !stopping && !holding) ? reading : 0,
    onRead,
    givesUp,
    settled:
      !running &&
      !resuming &&
      !holding &&
      (readWith === pending || stopping || !readable),
    resume: resumeQueued && resume,
    releasing,
    resuming,
  }
}
