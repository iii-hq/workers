import { useMemo } from 'react'
import type { ContextItems } from '@/lib/backend/context-items'
import { sideChatRows } from '@/lib/chat-aside'
import type { Conversation } from '@/types/chat'
import { collectSubagentDescendants } from '../active-subagents'
import { deriveLineage } from './lineage-tree'

/**
 * Changes when a sub-agent, at any depth, begins or ends a turn. Not with the
 * phases in between ("running tools"): each would ask the engine again, and
 * several busy agents would put every read off for good.
 */
export function subagentTick(
  conversations: readonly Conversation[],
  sessionId: string,
): string {
  return collectSubagentDescendants(conversations, sessionId)
    .descendants.map(({ conversation: c }) => `${c.id}:${c.status ?? ''}`)
    .join('|')
}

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
      deriveLineage({
        conversation,
        conversations,
        // Says how a chat is doing, never whether it is one of them.
        connectionState: 'connected',
        sideChats: sideChats
          ? sideChatRows(items?.side_chats, conversations, conversation.id)
          : undefined,
        engineSubagents: items?.subagents,
        nestedSubagents: items?.nested_subagents,
      }).total,
    [conversation, conversations, items, sideChats],
  )
}
