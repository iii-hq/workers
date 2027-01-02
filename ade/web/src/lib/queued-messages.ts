import { getTurnStatus } from '@/lib/backend/harness-send'
import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import type { TranscriptItem } from '@/lib/sessions/types'

/** What people sent to the chat that waits until its agent has a moment. */
export async function readQueued(
  id: string,
  timeoutMs: number,
): Promise<TranscriptItem[]> {
  const status = await getTurnStatus(await getIiiClient(), id, {
    timeoutMs,
  }).catch((error: unknown) => {
    // A chat without the harness has no queue.
    if (isFunctionNotFound(error)) return null
    throw error
  })
  return (status?.queued ?? [])
    .filter(({ channel = 'direct' }) => channel === 'direct')
    .map(
      ({ entry_id, message, origin }) =>
        ({
          entry_id,
          message,
          ...(origin ? { origin } : {}),
        }) as TranscriptItem,
    )
}
