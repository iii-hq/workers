import { useCallback } from 'react'
import type { ChatReading } from '@/hooks/use-chat-reading'
import { errText } from '@/lib/errors'
import { tellListFailure } from '@/lib/list-failure'
import type { Conversation } from '@/types/chat'

/** Keeps the last results of these chats for later, and says which it couldn't. */
export function useMarkUnread(
  { unread }: ChatReading,
  conversations: readonly Conversation[],
) {
  return useCallback(
    async (ids: readonly string[]) => {
      const chats = conversations.filter((c) => ids.includes(c.id))
      const results = await Promise.all(
        chats.map((c) => unread(c.id, c.statusChangedAt ?? c.updatedAt)),
      )
      const failed = chats.filter((_, at) => results[at].error !== undefined)
      if (failed.length === 0) return
      const why = results.find((result) => result.error !== undefined)?.error
      tellListFailure(
        `Not marked unread: ${failed.map((c) => `“${c.title}”`).join(', ')} (${errText(why)})`,
      )
    },
    [unread, conversations],
  )
}
