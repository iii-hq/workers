import type { Conversation } from '@/types/chat'

/** Only the list goes back in time. Keep the actual session clock in the
 * store so that an older snapshot cannot undo a later message. */
export function chatListRow(c: Conversation): Conversation {
  const mark = c.sessionMetadata?.cron_quiet
  if (
    c.status !== 'done' ||
    c.statusReason === 'stopped' ||
    typeof c.sessionMetadata?.cron_schedule !== 'string' ||
    !mark ||
    typeof mark !== 'object' ||
    !('through' in mark) ||
    mark.through !== c.updatedAt ||
    !('previous' in mark) ||
    typeof mark.previous !== 'number' ||
    !Number.isSafeInteger(mark.previous) ||
    mark.previous < c.createdAt ||
    mark.previous > c.updatedAt
  )
    return c

  return { ...c, quietThrough: c.updatedAt, updatedAt: mark.previous }
}
