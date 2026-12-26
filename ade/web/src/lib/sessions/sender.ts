/**
 * Which chat a message, a queued row or a stop came from (`sender`,
 * `stopped_by`). The harness writes it from the call itself, so it can be
 * shown as a fact. Absent means "not known to come from another chat": it
 * never proves that a person did it.
 */

export interface ChatSender {
  kind: 'session'
  sessionId: string
  /** The chat's title at that moment: only for a chat that is gone since. */
  title?: string
}

/** Null for a kind this console does not know, and for anything malformed. */
export function parseChatSender(raw: unknown): ChatSender | null {
  if (!raw || typeof raw !== 'object') return null
  const { kind, session_id, title } = raw as Record<string, unknown>
  if (kind !== 'session') return null
  if (typeof session_id !== 'string' || !session_id) return null
  return {
    kind,
    sessionId: session_id,
    ...(typeof title === 'string' && title.trim() ? { title } : {}),
  }
}
