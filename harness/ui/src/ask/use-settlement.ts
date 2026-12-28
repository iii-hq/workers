/** What the harness knows about a card, read again whenever its session changes. */

import type { Host } from '@iii-dev/console-ui'
import { useCallback, useEffect, useRef, useState } from 'react'
import { type AskEntry, type AskOutcome, readAskEntry, settlementsOf, watchAskSession } from '../lib/ask'

const SETTLEMENTS_ID = 'harness::ask::settlements'
const CALL_TIMEOUT_MS = 5000

export function useSettlement(host: Host, sessionId: string, questionId: string) {
  const [settlement, setSettlement] = useState<AskOutcome | undefined>(undefined)
  const [entry, setEntry] = useState<AskEntry | null | undefined>(undefined)
  const [readFailed, setReadFailed] = useState(false)
  const latest = useRef(0)

  const read = useCallback(async () => {
    const request = ++latest.current
    try {
      const next = await readAskEntry(host.iii, sessionId, questionId)
      const legacy =
        next === null
          ? settlementsOf(
              await host.iii.call(SETTLEMENTS_ID, { session_id: sessionId }, { timeoutMs: CALL_TIMEOUT_MS }),
            )
          : undefined
      if (request !== latest.current) return
      setEntry((previous) => next ?? previous ?? null)
      setReadFailed(false)
      if (legacy?.has(questionId)) setSettlement(legacy.get(questionId))
    } catch {
      if (request === latest.current) setReadFailed(true)
    }
  }, [host, sessionId, questionId])

  const acceptEntry = useCallback((next: AskEntry) => {
    latest.current += 1
    setEntry(next)
    setReadFailed(false)
  }, [])

  useEffect(() => {
    void read()
    const onVisibility = () => {
      if (document.visibilityState === 'visible') void read()
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => {
      latest.current += 1
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [read])

  return { settlement, entry, readFailed, read, acceptEntry }
}

/**
 * While the card is open, every change to its session re-reads it: a
 * settlement written anywhere (another tab answered) closes the card. One
 * scope per mounted card, so the same card in two panes keeps two handlers.
 */
export function useAskWatch(
  host: Host,
  view: { sessionId: string; questionId: string },
  open: boolean,
  read: () => Promise<void>,
) {
  const { sessionId, questionId } = view
  const [scope] = useState(() => `${questionId}-${Math.random().toString(36).slice(2, 10)}`)
  useEffect(() => {
    if (!open) return
    return watchAskSession(host.iii, sessionId, scope, () => void read())
  }, [host, sessionId, scope, open, read])
}
