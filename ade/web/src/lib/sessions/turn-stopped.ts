/**
 * Who stopped a run, when another chat did: the harness's `turn_stopped`
 * record (`{ turn_id, stopped_by }`), one per turn. A person's stop has none.
 */

import type { Message, SystemMessage } from '@/types/chat'
import { parseChatSender } from './sender'

export const TURN_STOPPED_CUSTOM_TYPE = 'turn_stopped'

/** The row; none for a stopper this console does not know. */
export function turnStoppedRow(
  entryId: string,
  data: unknown,
  timestamp: number,
): SystemMessage[] {
  const { turn_id, stopped_by } = (data ?? {}) as Record<string, unknown>
  const by = parseChatSender(stopped_by)
  if (!by) return []
  return [
    {
      id: entryId,
      role: 'system',
      kind: 'turn-stopped',
      tone: 'info',
      // Quoted: a title is another chat's text, and may hold a line break.
      content: `Stopped by ${by.title ? `the chat ${JSON.stringify(by.title)}` : 'another chat'}`,
      turnStopped: { by, turnId: typeof turn_id === 'string' ? turn_id : null },
      createdAt: timestamp,
    },
  ]
}

/**
 * The transcript without the general "stopped" notice (`e_<turn>_stopped`) of
 * a turn whose row says who stopped it. Decided on the whole list, because
 * the two can arrive in either order.
 */
export function withoutRepeatedStops(messages: Message[]): Message[] {
  const repeated = new Set<string>()
  for (const message of messages) {
    if (message.role !== 'system' || !message.turnStopped?.turnId) continue
    repeated.add(`e_${message.turnStopped.turnId}_stopped`)
  }
  if (repeated.size === 0) return messages
  return messages.filter(
    (message) =>
      !(
        message.role === 'system' &&
        !message.turnStopped &&
        repeated.has(message.id)
      ),
  )
}
