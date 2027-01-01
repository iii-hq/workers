import { useCallback, useEffect, useRef, useState } from 'react'
import type { AskEntry, AskList } from '@/lib/backend/ask-questions'
import type { ChatBackend } from '@/lib/backend/types'
import { isFunctionNotFound } from '@/lib/errors'

/** Waits between reads after a failed one; the last repeats. */
const RETRY_MS = [1_000, 3_000, 10_000, 30_000]

/**
 * The chat's questions as the harness stores them, read again on every ask
 * event, reconnect, turn boundary (`refreshKey`) and return to the window.
 * `null` until the first read: nothing is known, so nothing counts as closed.
 * A failed read keeps the last answer and is tried again. `onRead` hears each
 * answer before it shows.
 */
export function useQuestionEntries({
  backend,
  sessionId,
  enabled,
  refreshKey,
  onRead,
}: {
  backend: Pick<ChatBackend, 'questions' | 'onAskChanged'>
  sessionId: string
  enabled: boolean
  refreshKey: unknown
  onRead: (entries: readonly AskEntry[]) => void
}): {
  entries: readonly AskEntry[] | null
  /** A card in the transcript takes any message for its answer. */
  cardTakesMessages: boolean
  /** The questions could not be read: nobody here can answer them. */
  failed: boolean
  refresh: () => void
} {
  const { questions, onAskChanged } = backend
  const [asks, setAsks] = useState<AskList | null>(null)
  const [failed, setFailed] = useState(false)
  const onReadRef = useRef(onRead)
  onReadRef.current = onRead
  const refreshRef = useRef(() => {})

  // biome-ignore lint/correctness/useExhaustiveDependencies: a turn boundary is a re-read trigger.
  useEffect(() => {
    if (!enabled || !questions) return
    let live = true
    let request = 0
    let failures = 0
    let timer: ReturnType<typeof setTimeout> | undefined
    const refresh = () => {
      const mine = ++request
      clearTimeout(timer)
      questions.list(sessionId).then(
        (next) => {
          if (!live || mine !== request) return
          failures = 0
          onReadRef.current(next.questions)
          setFailed(false)
          setAsks(next)
        },
        (error) => {
          if (!live || mine !== request) return
          setFailed(true)
          // A harness without the store: its cards answer for themselves.
          if (isFunctionNotFound(error)) return
          const wait = RETRY_MS[Math.min(failures, RETRY_MS.length - 1)]
          failures += 1
          timer = setTimeout(refresh, wait)
        },
      )
    }
    refreshRef.current = refresh
    refresh()
    const off = onAskChanged?.(sessionId, refresh)
    const onVisible = () => {
      if (document.visibilityState === 'visible') refresh()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      live = false
      clearTimeout(timer)
      off?.()
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [questions, onAskChanged, sessionId, enabled, refreshKey])

  return {
    entries: asks?.questions ?? null,
    cardTakesMessages: asks?.cardTakesMessages ?? false,
    failed,
    refresh: useCallback(() => refreshRef.current(), []),
  }
}
