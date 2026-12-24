import { useMemo } from 'react'
import type { ContextItems } from '@/lib/backend/context-items'
import { sideChatRows } from '@/lib/chat-aside'
import type { Conversation } from '@/types/chat'
import { deriveLineage } from './lineage-tree'

/** How many chats "Related chats" lists under a chat: the tab counts the same. */
export function useRelatedChatCount(
  conversation: Conversation,
  conversations: readonly Conversation[],
  items: ContextItems | null,
  /** The engine has side chats. */
  sideChats: boolean,
): number {
  return useMemo(
    () =>
      items
        ? deriveLineage({
            conversation,
            conversations,
            // Says how a chat is doing, never whether it is one of them.
            connectionState: 'connected',
            sideChats: sideChats
              ? sideChatRows(items.side_chats, conversations, conversation.id)
              : undefined,
            engineSubagents: items.subagents,
          }).total
        : 0,
    [conversation, conversations, items, sideChats],
  )
}
