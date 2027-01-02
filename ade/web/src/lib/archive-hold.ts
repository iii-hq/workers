import { isAwaitingAnswer } from '@/lib/chat-activity'
import { sideChatOf } from '@/lib/chat-aside'
import { rowActivity } from '@/lib/chat-row-activity'
import type { Conversation } from '@/types/chat'

/**
 * What speaks against archiving a chat: it, one of its sub-agents or one of
 * its side chats is at `work`, or `asks` the person something. The engine
 * stops neither, but the list would no longer show them.
 */
export type ArchiveHold = 'work' | 'asks'

function holdOf(c: Conversation): ArchiveHold | undefined {
  // As its row says: one that goes on with its question open is at work.
  if (c.status === 'working')
    return ['approval', 'question', 'action'].includes(rowActivity(c))
      ? 'asks'
      : 'work'
  return c.needsYou !== undefined || isAwaitingAnswer(c) ? 'asks' : undefined
}

/** What holds each chat, through everything below it; work comes first. */
export function archiveHolds(
  conversations: readonly Conversation[],
): ReadonlyMap<string, ArchiveHold> {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const holds = new Map<string, ArchiveHold>()
  for (const conversation of conversations) {
    const hold = holdOf(conversation)
    if (!hold) continue
    const seen = new Set<string>()
    let at: Conversation | undefined = conversation
    while (at && !seen.has(at.id)) {
      seen.add(at.id)
      if (hold === 'work' || !holds.has(at.id)) holds.set(at.id, hold)
      const above: string | null = at.parentId ?? sideChatOf(at)
      at = above ? byId.get(above) : undefined
    }
  }
  return holds
}
