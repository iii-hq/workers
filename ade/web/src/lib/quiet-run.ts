import { AWAITING_ANSWER_REASON, endsOnQuestion } from '@/lib/chat-activity'
import type { Conversation } from '@/types/chat'

type Row = Pick<
  Conversation,
  | 'sessionMetadata'
  | 'serverStatusUpdatedAt'
  | 'serverActivityAt'
  | 'status'
  | 'statusReason'
> &
  Partial<Pick<Conversation, 'createdAt' | 'messages'>>

/** A worker can suggest a place in the list only for this exact finish. */
function finish(c: Row) {
  const mark = c.sessionMetadata?.quiet_turn
  if (
    c.status !== 'done' ||
    c.statusReason != null ||
    !mark ||
    typeof mark !== 'object' ||
    !('through' in mark) ||
    typeof mark.through !== 'number' ||
    !Number.isSafeInteger(mark.through) ||
    c.serverStatusUpdatedAt === undefined ||
    mark.through !==
      Math.max(c.serverStatusUpdatedAt, c.serverActivityAt ?? -Infinity) ||
    mark.through > Date.now() ||
    !('previous' in mark) ||
    typeof mark.previous !== 'number' ||
    !Number.isSafeInteger(mark.previous) ||
    c.createdAt === undefined ||
    !Number.isSafeInteger(c.createdAt) ||
    mark.previous < c.createdAt ||
    mark.previous >= mark.through ||
    ('awaiting_answer' in mark && typeof mark.awaiting_answer !== 'boolean')
  )
    return null

  const { previous, through } = mark
  const messages = c.messages ?? []
  if (
    endsOnQuestion(messages) ||
    messages.some(
      (m) =>
        m.createdAt > through ||
        (m.role === 'function-call' && m.pendingApproval),
    )
  )
    return null

  return {
    previous,
    through,
    awaiting: 'awaiting_answer' in mark && mark.awaiting_answer === true,
  }
}

export function quietRun(c: Row) {
  const mark = finish(c)
  return mark && !mark.awaiting && mark.through === c.serverStatusUpdatedAt
    ? mark
    : null
}

/** Only the list goes back in time. Keep the session clock in the store. */
export function chatListRow(c: Conversation): Conversation {
  const mark = finish(c)
  if (!mark) return c
  // An older harness could start another turn over an unanswered question.
  if (mark.awaiting) return { ...c, statusReason: AWAITING_ANSWER_REASON }
  return { ...c, updatedAt: mark.previous }
}
