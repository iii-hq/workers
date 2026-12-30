import { useMemo } from 'react'
import type { Conversation } from '@/types/chat'
import { useClockValue } from './use-clock-value'

/**
 * The time as far as snoozes go: the latest wake time of these chats that has
 * come. It is read off the page's one clock and only changes when a chat is
 * due, or no longer is because the computer's clock was set back.
 */
export function useWakeTime(
  conversations: readonly Pick<Conversation, 'snoozed'>[],
): number {
  const wakes = useMemo(
    () => [...new Set(conversations.flatMap((c) => c.snoozed?.until ?? []))],
    [conversations],
  )
  return Number(
    useClockValue((now) =>
      String(
        wakes.reduce((last, at) => (at <= now && at > last ? at : last), 0),
      ),
    ),
  )
}
