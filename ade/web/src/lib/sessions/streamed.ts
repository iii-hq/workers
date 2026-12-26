/**
 * Puts a streaming reply together from `session::on-message-streamed`, which
 * carries what each write changed instead of the whole message.
 *
 * Every piece names the revision it applies to. Holding another one means that
 * something was missed (an event got lost, or the chat was opened in the
 * middle of the reply): the message is then read, and the pieces that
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

/** The first wait after a read that failed; each further one is twice as long, up to the longest. */
export const READ_AGAIN_MS = 1_000
const LONGEST_WAIT_MS = 5_000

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
  /** Reads every reply that still streams: something may have been missed. */
  readAgain(): void
  dispose(): void
}

export function streamedReplies(options: {
  sessionId: string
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
    read(event.entry_id, READ_AGAIN_MS)
  }

  const read = (entryId: string, wait: number) => {
    // The newest one tells what the read has to bring; it brings the others.
    reading.set(entryId, (reading.get(entryId) ?? []).slice(-1))
    options.read(entryId).then(
      (stored) => {
        if (!disposed) land(entryId, stored)
      },
      () => {
        // Not left to the next piece: the writer may have stopped for good.
        setTimeout(() => {
          if (disposed) return
          const last = held.get(entryId)?.revision ?? -1
          const missing = reading.get(entryId) ?? []
          if (missing.every(({ revision }) => revision <= last)) {
            reading.delete(entryId)
          } else read(entryId, Math.min(wait * 2, LONGEST_WAIT_MS))
        }, wait)
      },
    )
  }

  /** What was read, and the pieces that came meanwhile on top of it. */
  const land = (entryId: string, stored: StoredMessage | null) => {
    const pieces = reading.get(entryId) ?? []
    reading.delete(entryId)
    if (!stored) return
    if (whole(entryId, stored)) {
      const { message, revision } = stored
      const ended = !(message.role === 'assistant' && message.streaming)
      options.onUpdate({
        session_id: options.sessionId,
        entry_id: entryId,
        message,
        // Just below its own when the reply has ended: the event of that
        // write has its time and origin, and counts however late it comes.
        revision: ended ? revision - 0.5 : revision,
        origin: held.get(entryId)?.origin,
        // Of the newest piece: after several tries the first one is old.
        timestamp: pieces.at(-1)?.timestamp ?? Date.now(),
      })
    }
    for (const piece of pieces) take(piece)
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
    readAgain() {
      for (const [entryId, { reply }] of held) {
        if (reply && !reading.has(entryId)) read(entryId, READ_AGAIN_MS)
      }
    },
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
