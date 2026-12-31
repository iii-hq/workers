import { useCallback, useEffect, useState } from 'react'
import type {
  ChatBackend,
  ResumeOptions,
  ResumeState,
} from '@/lib/backend/types'

/** The longest a timer can wait. */
const LONGEST_MS = 2 ** 31 - 1

export interface ResumeInput {
  conversationId: string
  /** Nothing runs, and somebody who may resume it looks at the chat. */
  idle: boolean
  /** Held messages, and when the chat last changed. Another value asks the
   *  harness again. */
  held: number
  revision: number
  resumeState: ChatBackend['resumeState']
  onResumeChanged: ChatBackend['onResumeChanged']
  resumeTurn: ChatBackend['resumeTurn']
  /** What the next turn runs on, as the composer shows it. */
  picked: Omit<ResumeOptions, 'turnId'>
  /** Runs the click, says what it throws, and reads the queue again
   *  (`useHeldQueue`). */
  releasing: (
    release: () => Promise<unknown>,
    said: (error: unknown) => string,
  ) => Promise<void>
}

const reasonOf = (error: unknown) =>
  error instanceof Error ? error.message : String(error)

/**
 * The send button's Resume: whether the harness can go on with an idle chat,
 * and the click. The harness decides; nothing here reads the transcript.
 */
export function useResume({
  conversationId,
  idle,
  held,
  revision,
  resumeState,
  onResumeChanged,
  resumeTurn,
  picked,
  releasing,
}: ResumeInput) {
  const [known, setKnown] = useState<
    (ResumeState & { conversationId: string }) | null
  >(null)
  const [reads, setReads] = useState(0)
  // The chat whose click is not answered yet: another can be open by then.
  const [asking, setAsking] = useState<string | null>(null)
  const [unread, setUnread] = useState(false)

  // biome-ignore lint/correctness/useExhaustiveDependencies: `held`, `revision` and `reads` ask again
  useEffect(() => {
    if (!idle || !resumeState) {
      setKnown(null)
      return
    }
    let left = false
    let timer: ReturnType<typeof setTimeout> | undefined
    resumeState(conversationId).then(
      (state) => {
        if (left) return
        setUnread(false)
        setKnown({ ...state, conversationId })
        if (!state.untilMs) return
        // The server's clock can be behind: then it still says no at the time.
        const wait = Math.max(state.untilMs - Date.now(), 1_000)
        timer = setTimeout(
          () => setReads((count) => count + 1),
          Math.min(wait, LONGEST_MS),
        )
      },
      () => {
        if (left) return
        setKnown(null)
        setUnread(true)
      },
    )
    return () => {
      left = true
      clearTimeout(timer)
    }
  }, [conversationId, idle, resumeState, held, revision, reads])

  const state = known?.conversationId === conversationId ? known : null
  // What stands in the way goes without the chat changing: the harness says when.
  const waits = idle && (unread || !!state?.passing)
  useEffect(() => {
    if (!waits) return
    return onResumeChanged?.(conversationId, () =>
      setReads((count) => count + 1),
    )
  }, [waits, onResumeChanged, conversationId])
  const busy = asking === conversationId
  const resume = useCallback(async () => {
    if (!resumeTurn || !state?.how || busy) return
    const { turnId } = state
    const is = (id: string | undefined) => id === conversationId
    setAsking(conversationId)
    await releasing(
      async () => {
        await resumeTurn(conversationId, { turnId, ...picked })
        // Until the chat shows it running, the same is not offered again.
        setKnown((now) => (is(now?.conversationId) ? null : now))
      },
      (error) => `could not resume: ${reasonOf(error)}`,
    )
    setReads((count) => count + 1)
    setAsking((now) => (is(now ?? undefined) ? null : now))
  }, [resumeTurn, state, busy, releasing, conversationId, picked])

  return {
    /** Absent: there is nothing to go on with. */
    resume: idle && state?.how && resumeTurn ? resume : undefined,
    resuming: busy,
    /** The harness has not said yet whether it can. */
    reading: idle && !!resumeState && !state && !unread,
  }
}
