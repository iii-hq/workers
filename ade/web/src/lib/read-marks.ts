import { isChildSession } from '@/lib/archive-calls'
import type { Conversation } from '@/types/chat'

/** How far the person has seen a main chat, as the engine keeps it
 *  (`session::mark-read`, epoch ms). */
export function readAtIn(
  metadata: Readonly<Record<string, unknown>> | undefined,
): number | undefined {
  const at = metadata?.read_at
  return typeof at === 'number' ? at : undefined
}

export type ReadableChat = Pick<
  Conversation,
  | 'id'
  | 'status'
  | 'statusReason'
  | 'statusChangedAt'
  | 'updatedAt'
  | 'parentId'
  | 'sessionMetadata'
>

/** Its last turn left something to read. */
export const hasResult = (chat: ReadableChat): boolean =>
  !isChildSession(chat) &&
  chat.status === 'done' &&
  chat.statusReason !== 'stopped'

/** The engine's own rule: a chat it has no mark for counts as read. */
export const isUnread = (
  chat: ReadableChat,
  readAt: number | undefined,
): boolean =>
  hasResult(chat) &&
  readAt !== undefined &&
  chat.statusChangedAt !== undefined &&
  chat.statusChangedAt > readAt
