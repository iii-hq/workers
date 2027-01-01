import { useCallback, useRef, useState } from 'react'
import { formatTokens } from '@/lib/autocompact'
import type { ChatBackend } from '@/lib/backend/types'
import type { ModelId } from '@/types/chat'

/** How a "Compact now" stands. `refused`: nothing was wrong, nothing was done. */
export type CompactNowState =
  | { phase: 'idle' }
  | { phase: 'running' }
  | { phase: 'done' | 'refused' | 'failed'; title: string; detail: string }

export interface CompactNow {
  state: CompactNowState
  run: () => void
  /** What the button does, when it is not iii that compacts. */
  note?: string
}

const IDLE: CompactNowState = { phase: 'idle' }

/**
 * "Compact now": the compaction a person asks for from the meter, where
 * `/compact` is the same thing typed. On iii it is `harness::compact`, which
 * answers once the summary is written, so the button can wait and say how it
 * went; the transcript gets the same notice and marker either way. Another
 * agent that compacts takes `/compact` as a message, and its turn is the
 * answer.
 */
export function useCompactNow({
  sessionId,
  model,
  backend,
  command,
  harnessName,
  compacting,
  onSend,
}: {
  sessionId: string
  model: ModelId | null
  backend: Pick<ChatBackend, 'compactSession'>
  /** Whether iii itself compacts here, or the agent takes `/compact`; null: neither. */
  command: 'iii' | 'message' | null
  harnessName: string
  /** The session's status line says a compaction is under way, whoever asked. */
  compacting: boolean
  onSend: (text: string) => void
}): CompactNow | null {
  const [asked, setAsked] = useState<{
    sessionId: string
    state: CompactNowState
  } | null>(null)
  const running = useRef(new Set<string>())
  const { compactSession } = backend

  const run = useCallback(() => {
    if (command === 'message') {
      onSend('/compact')
      return
    }
    if (!compactSession || !model || running.current.has(sessionId)) return
    running.current.add(sessionId)
    const settle = (state: CompactNowState) => setAsked({ sessionId, state })
    settle({ phase: 'running' })
    void compactSession(sessionId, model)
      .catch((error: unknown) => ({
        status: 'error' as const,
        message: error instanceof Error ? error.message : String(error),
      }))
      .then((result) => {
        running.current.delete(sessionId)
        if (result.status === 'ok') {
          settle({
            phase: 'done',
            title:
              result.tokensBefore > 0
                ? `Compacted from ${formatTokens(result.tokensBefore)} tokens`
                : 'Compacted',
            detail: 'The numbers above change with the next reply.',
          })
        } else if (result.status === 'empty') {
          settle({
            phase: 'refused',
            title: 'Nothing to compact yet',
            detail: 'The conversation still fits word for word.',
          })
        } else if (result.status === 'busy') {
          settle({
            phase: 'refused',
            title: 'Already compacting',
            detail: 'Wait for it to finish, then try again.',
          })
        } else {
          settle({
            phase: 'failed',
            title: 'Not compacted',
            detail: result.message,
          })
        }
      })
  }, [command, compactSession, model, onSend, sessionId])

  if (command === null || (command === 'iii' && !(compactSession && model)))
    return null
  const own = asked?.sessionId === sessionId ? asked.state : IDLE
  return {
    state: compacting ? { phase: 'running' } : own,
    run,
    ...(command === 'message'
      ? { note: `Sends /compact to ${harnessName}.` }
      : {}),
  }
}
