import type { Conversation } from '@/types/chat'
import { isChildSession } from './archive-calls'
import { hideSideChats } from './chat-aside'
import { loadArrangement } from './chat-list-arrangement'
import {
  CHAT_PROJECT_KEY_PREFIX,
  projectGroupKeyOf,
} from './conversation-groups'
import {
  compareConversations,
  filterConversationsByKind,
  loadConversationListView,
} from './conversation-view'

/** What a chat list tells of its order, for who goes on without it. */
export interface SeenOrder {
  /** The main chats as it shows them; null while it is out of sight. */
  read: (() => readonly string[]) | null
  /** As it showed them last. */
  last: readonly string[] | null
}

/**
 * The main chats a person goes on to while the list is out of sight, as in a
 * narrow pane: as it was seen last, and behind them what came since. Never
 * one the list wouldn't show, such as an automation's that its filter hides.
 */
export function orderWithoutList(
  seen: readonly string[] | null,
  conversations: readonly Conversation[],
  pinned: readonly string[],
): string[] {
  const { kinds, sort } = loadConversationListView()
  const { archivedChats, archivedGroups } = loadArrangement()
  const filed = (c: Conversation) =>
    archivedChats.includes(c.id) ||
    archivedGroups.includes(`${CHAT_PROJECT_KEY_PREFIX}${c.projectId}`) ||
    archivedGroups.includes(
      projectGroupKeyOf({ conversation: c, children: [], depth: 0 }) ?? '',
    )
  const main = filterConversationsByKind(hideSideChats(conversations), kinds)
    .filter((c) => !c.draft && !isChildSession(c) && !filed(c))
    .sort((a, b) => compareConversations(a, b, sort))
    .map((c) => c.id)
  const there = new Set(main)
  return [...new Set([...(seen ?? []), ...pinned, ...main])].filter((id) =>
    there.has(id),
  )
}
