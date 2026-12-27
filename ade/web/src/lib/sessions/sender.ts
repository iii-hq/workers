/**
 * What a message, a queued row or a stop came from (`sender`, `stopped_by`):
 * another chat, or a worker by itself. The harness writes it from the call
 * itself. Absent means "not known to come from anything else": it never proves
 * that a person did it.
 */

export interface ChatSender {
  kind: 'session'
  sessionId: string
  /** The chat's title at that moment: only for a chat that is gone since. */
  title?: string
}

/** A worker that sent by itself: a schedule, a workflow, or any other. */
export interface WorkerSender {
  kind: 'schedule' | 'workflow' | 'worker'
  /** The worker's name, as the engine knows it. */
  worker: string
  /** What in it sent, in the worker's own words: a schedule's name and id. */
  name?: string
  id?: string
}

export type MessageSender = ChatSender | WorkerSender

const WORKER_KINDS: readonly unknown[] = ['schedule', 'workflow', 'worker']

const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

/**
 * Who sent a message. Null for a kind this console does not know, and for
 * anything malformed: such a message is drawn as a person's own.
 */
export function parseMessageSender(raw: unknown): MessageSender | null {
  const chat = parseChatSender(raw)
  if (chat || !raw || typeof raw !== 'object') return chat
  const { kind, worker, name, id } = raw as Record<string, unknown>
  const by = text(worker)
  if (!WORKER_KINDS.includes(kind) || !by) return null
  const [named, known] = [text(name), text(id)]
  return {
    kind: kind as WorkerSender['kind'],
    worker: by,
    ...(named ? { name: named } : {}),
    ...(known ? { id: known } : {}),
  }
}

/** What kind of sender it is, for text that must not carry a sender's own words. */
export const senderKind = (sender: MessageSender): string =>
  sender.kind === 'session' ? 'Another chat' : `A ${sender.kind}`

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
