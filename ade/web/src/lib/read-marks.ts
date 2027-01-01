import { isChildSession } from '@/lib/archive-calls'
import { wokeAt } from '@/lib/chat-snooze'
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
  | 'snoozed'
  | 'hydrated'
>

/** Its last turn left something to read. */
export const hasResult = (chat: ReadableChat): boolean =>
  !isChildSession(chat) &&
  chat.status === 'done' &&
  chat.statusReason !== 'stopped'

/** When its last turn ended. */
export const endedAt = (
  chat: Pick<Conversation, 'statusChangedAt' | 'updatedAt'>,
): number => chat.statusChangedAt ?? chat.updatedAt

/**
 * The newest that opening a chat takes in: a reply, a failure, that it woke.
 * One time for all of them, since `session::mark-unread` puts the mark back
 * before the reply, and before a wake with it. The engine keeps none for a
 * sub-agent or a side chat.
 */
export function newsAt(chat: ReadableChat, now: number): number | undefined {
  if (isChildSession(chat)) return undefined
  const ended =
    hasResult(chat) || chat.status === 'error' ? endedAt(chat) : undefined
  const woke = wokeAt(chat, now)
  return ended === undefined || woke === undefined
    ? (ended ?? woke)
    : Math.max(ended, woke)
}

/** The engine's own rule: a chat it has no mark for counts as read. */
export const isUnread = (
  chat: ReadableChat,
  readAt: number | undefined,
): boolean =>
  hasResult(chat) &&
  readAt !== undefined &&
  chat.statusChangedAt !== undefined &&
  chat.statusChangedAt > readAt
