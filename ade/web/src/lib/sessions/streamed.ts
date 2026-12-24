/**
 * Puts a streaming reply together from `session::on-message-streamed`, which
 * carries what each write changed instead of the whole message.
 *
 * Every piece names the revision it applies to. Holding another one means that
 * something was missed (an event got lost, or the chat was opened in the
 * middle of the reply): the message is then read once, and the pieces that
 * came meanwhile go on top. A text with a gap is never handed on, and every
 * message handed on is a new object, as if it had arrived whole.
 */

import type {
  AgentMessage,
  ContentBlock,
  MessageStreamedEvent,
  MessageUpdatedEvent,
} from './types'

type Reply = Extract<AgentMessage, { role: 'assistant' }>

/** A stored message as `session::get-message` answers it. */
export interface StoredMessage {
  revision: number
  message: AgentMessage
  origin?: Record<string, unknown>
}

/** After a read that failed, the pieces of this long wait for no new one. */
export const READ_AGAIN_MS = 1_000

interface Held {
  revision: number
  /** Absent once the reply has ended: late pieces are dropped by revision. */
  reply?: Reply
  origin?: Record<string, unknown>
}

export interface StreamedReplies {
  /** A message that arrived whole: from here on it is what is held. */
  whole(entryId: string, stored: StoredMessage): void
  piece(event: MessageStreamedEvent): void
  dispose(): void
}

export function streamedReplies(options: {
  read: (entryId: string) => Promise<StoredMessage | null>
  onUpdate: (event: MessageUpdatedEvent) => void
}): StreamedReplies {
  const held = new Map<string, Held>()
  /** Replies being read, each with the pieces that came since. */
  const reading = new Map<string, MessageStreamedEvent[]>()
  let disposed = false

  const whole = (entryId: string, stored: StoredMessage): boolean => {
    const last = held.get(entryId)
    if (last && stored.revision <= last.revision) return false
    const { message, revision, origin } = stored
    if (message.role !== 'assistant') return true
    held.set(entryId, {
      revision,
      ...(message.streaming ? { reply: message } : {}),
      origin: origin ?? last?.origin,
    })
    return true
  }

  const catchUp = (event: MessageStreamedEvent) => {
    const waiting = reading.get(event.entry_id)
    if (waiting) {
      waiting.push(event)
      return
    }
    reading.set(event.entry_id, [event])
    options.read(event.entry_id).then(
      (stored) => {
        const pieces = reading.get(event.entry_id) ?? []
        reading.delete(event.entry_id)
        if (disposed || !stored) return
        if (whole(event.entry_id, stored)) {
          options.onUpdate({
            session_id: event.session_id,
            entry_id: event.entry_id,
            message: stored.message,
            revision: stored.revision,
            origin: held.get(event.entry_id)?.origin,
            timestamp: event.timestamp,
          })
        }
        for (const piece of pieces) take(piece)
      },
      () => {
        // The reply is written again soon: a later piece reads it then.
        setTimeout(() => reading.delete(event.entry_id), READ_AGAIN_MS)
      },
    )
  }

  const take = (event: MessageStreamedEvent) => {
    const last = held.get(event.entry_id)
    if (last && event.revision <= last.revision) return
    const complete = event.after === undefined
    if (!last?.reply || !(complete || event.after === last.revision)) {
      catchUp(event)
      return
    }
    const content = changed(complete ? [] : last.reply.content, event)
    if (!content) {
      catchUp(event)
      return
    }
    const reply: Reply = { ...last.reply, content }
    held.set(event.entry_id, { ...last, revision: event.revision, reply })
    options.onUpdate({
      session_id: event.session_id,
      entry_id: event.entry_id,
      message: reply,
      revision: event.revision,
      origin: last.origin,
      timestamp: event.timestamp,
    })
  }

  return {
    whole: (entryId, stored) => void whole(entryId, stored),
    piece: take,
    dispose() {
      disposed = true
      held.clear()
      reading.clear()
    },
  }
}

/** `before` with the changes of `event`; `null` when they don't fit on it. */
function changed(
  before: ContentBlock[],
  event: MessageStreamedEvent,
): ContentBlock[] | null {
  const content = before.slice(0, event.blocks)
  for (const change of event.changes) {
    if ('block' in change) {
      content[change.index] = change.block
      continue
    }
    const block = content[change.index]
    if (block?.type !== 'text' && block?.type !== 'thinking') return null
    if (block.text.length !== change.at) return null
    content[change.index] = { ...block, text: block.text + change.append }
  }
  // `includes`, unlike `some`, also sees a place that was skipped.
  return content.length === event.blocks &&
    !content.includes(undefined as never)
    ? content
    : null
}
