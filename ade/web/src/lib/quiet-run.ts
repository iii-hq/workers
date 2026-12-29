import { AWAITING_ANSWER_REASON } from '@/lib/chat-activity'
import type { Conversation } from '@/types/chat'

type Row = Pick<Conversation, 'sessionMetadata' | 'serverStatusUpdatedAt'> & {
  createdAt?: number
}

/** A schedule's lasting chat, or one made for a single run. */
export function ofSchedule(c: Pick<Conversation, 'sessionMetadata'>): boolean {
  const metadata = c.sessionMetadata
  return (
    typeof metadata?.cron_schedule === 'string' ||
    typeof metadata?.cron_schedule_run === 'string'
  )
}

/** A verdict can arrive after the next answer. Its interval still tells us
 * which finishes to forget, but only the latest verdict moves the row. */
export function quietRun(c: Row) {
  const mark = c.sessionMetadata?.cron_quiet
  if (
    !ofSchedule(c) ||
    !mark ||
    typeof mark !== 'object' ||
    !('through' in mark) ||
    typeof mark.through !== 'number' ||
    !Number.isSafeInteger(mark.through) ||
    c.serverStatusUpdatedAt === undefined ||
    !('previous' in mark) ||
    typeof mark.previous !== 'number' ||
    !Number.isSafeInteger(mark.previous) ||
    mark.previous < (c.createdAt ?? 0) ||
    mark.previous > mark.through
  )
    return null

  return {
    previous: mark.previous,
    through: mark.through,
    awaiting: 'awaiting_answer' in mark && mark.awaiting_answer === true,
  }
}

/** Only the list goes back in time. Keep the session clock in the store. */
export function chatListRow(c: Conversation): Conversation {
  const mark = quietRun(c)
  if (
    !mark ||
    c.status !== 'done' ||
    c.statusReason === 'stopped' ||
    // A metadata write can put the session clock ahead of the done event.
    (c.serverStatusUpdatedAt ?? Infinity) > mark.through ||
    (c.serverActivityAt ?? -Infinity) > mark.through
  )
    return c

  return {
    ...c,
    updatedAt: mark.previous,
    statusReason: mark.awaiting ? AWAITING_ANSWER_REASON : c.statusReason,
  }
}
