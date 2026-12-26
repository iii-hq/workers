import { useEffect, useState } from 'react'
import { fetchTranscriptTail } from '@/lib/sessions/api'
import type { TranscriptItem } from '@/lib/sessions/types'
import { subagentCardPreview } from './subagentDisplay'

/** The newest steps are enough: a run of calls counts as one. */
const TAIL_BLOCKS = 5
const MAX_KEPT = 100

/** The last text an agent wrote on a page, as one short line. */
export function lastWords(items: readonly TranscriptItem[]): string | null {
  for (const { message } of [...items].reverse()) {
    if (message?.role !== 'assistant') continue
    const preview = subagentCardPreview(
      message.content
        .map((block) => (block.type === 'text' ? block.text : ''))
        .join('\n'),
    )
    if (preview) return preview
  }
  return null
}

const kept = new Map<string, Promise<string | null>>()

/** Read once for each state of the chat; a read that failed is not kept. */
function readLastWords(
  sessionId: string,
  updatedAt: number | null,
): Promise<string | null> {
  const key = `${sessionId}@${updatedAt}`
  const known = kept.get(key)
  if (known) return known
  const read = fetchTranscriptTail(sessionId, { limit: TAIL_BLOCKS }).then(
    (page) => lastWords(page.items),
  )
  // Nothing says when a chat without a time changes: read it at each look.
  if (updatedAt === null) return read
  kept.set(key, read)
  read.catch(() => kept.delete(key))
  const [oldest] = kept.keys()
  if (kept.size > MAX_KEPT && oldest) kept.delete(oldest)
  return read
}

export type LastWords =
  | { phase: 'loading' }
  | { phase: 'failed' }
  | { phase: 'ready'; text: string | null }

/**
 * What the chat said last. Mounting this is what reads it, once: a chat that
 * goes on writing meanwhile is not read again until the next look. `at` is
 * when it last changed, for a chat that rests; without it nothing is kept.
 */
export function useLastWords(
  sessionId: string,
  at: number | null | undefined,
): LastWords {
  const [updatedAt] = useState(at || null)
  const [state, setState] = useState<LastWords>({ phase: 'loading' })
  useEffect(() => {
    let alive = true
    readLastWords(sessionId, updatedAt).then(
      (text) => alive && setState({ phase: 'ready', text }),
      () => alive && setState({ phase: 'failed' }),
    )
    return () => {
      alive = false
    }
  }, [sessionId, updatedAt])
  return state
}
