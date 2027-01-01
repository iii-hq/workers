import type { StatusChangedEvent } from '@/lib/sessions/types'
import type { Conversation, StatusSince } from '@/types/chat'

/**
 * Since when a chat has had its status, after one more
 * `session::on-status-changed`. The session itself does not store it
 * (`updated_at` moves with every write), so it is only known for a change
 * this tab heard: after a reload a running chat says "Working" without
 * minutes until its next turn.
 */
export function nextStatusSince(
  previous: StatusSince | undefined,
  event: Pick<
    StatusChangedEvent,
    'status' | 'previous_status' | 'status_reason'
  > &
    Partial<Pick<StatusChangedEvent, 'timestamp'>>,
  /** This browser's clock, which the minutes are counted on: the engine's can
   *  be ahead of it or behind. */
  now: number,
): StatusSince {
  const { status, status_reason: reason } = event
  const held = previous?.status === status ? previous : undefined
  return {
    status,
    // An event with the same status only changes the phase: the start stays.
    since: event.previous_status === status ? held?.since : now,
    // The session's own time of it moves with every write, a rename too.
    at: event.previous_status === status ? held?.at : event.timestamp,
    reason,
    // Delivery is at least once: the same phase again keeps its start.
    reasonSince: held && held.reason === reason ? held.reasonSince : now,
  }
}

/**
 * The list once the connection dropped: turns can end and start unheard from
 * here on, so no status keeps when it began. The same list when none had it.
 */
export function withoutStatusSince(
  conversations: Conversation[],
): Conversation[] {
  if (!conversations.some((c) => c.statusSince)) return conversations
  return conversations.map((c) =>
    c.statusSince ? { ...c, statusSince: undefined } : c,
  )
}
