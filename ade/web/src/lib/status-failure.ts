import type { SessionMeta } from '@/lib/sessions/types'
import { USAGE_LIMIT_FAILURE_CODE } from '@/lib/turn-failure'
import type { Conversation, StatusFailure } from '@/types/chat'

/** The latest time a `Date` can hold: one past it throws once it is written out. */
const MAX_DATE_MS = 8.64e15

/**
 * Why a session's last turn failed, as the engine sent it. `undefined` from a
 * session-manager without the field, which leaves only the error's words.
 */
export function statusFailureOf(
  wire: SessionMeta['status_failure'],
): StatusFailure | undefined {
  if (typeof wire?.code !== 'string' || !wire.code) return undefined
  const resetsAtMs = wire.resets_at_ms
  return typeof resetsAtMs === 'number' && Math.abs(resetsAtMs) <= MAX_DATE_MS
    ? { code: wire.code, resetsAtMs }
    : { code: wire.code }
}

/** Whether a chat's last turn ended on a used-up usage limit. */
export function isLimited(
  conversation: Pick<Conversation, 'status' | 'statusFailure'>,
): boolean {
  return (
    conversation.status === 'error' &&
    conversation.statusFailure?.code === USAGE_LIMIT_FAILURE_CODE
  )
}
