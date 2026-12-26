import { linkedItems } from '@/lib/linked-items'
import type { Conversation } from '@/types/chat'
import type { ConversationBadges } from './conversation-thread'
import { linkedItemBadges } from './LinkedItemBadges'

const known = new WeakMap<object, ConversationBadges | undefined>()

/**
 * The badges of what a chat itself is linked to, out of the metadata the list
 * already has: nothing is asked of the engine. The links of a tree are on its
 * root, so a sub-agent's row does not repeat them under it.
 *
 * A chat can have a hundred links and is a new object with every few words of
 * a reply, so they are read again only when its metadata is another.
 */
export function conversationBadges({
  sessionMetadata,
}: Pick<Conversation, 'sessionMetadata'>): ConversationBadges | undefined {
  if (!sessionMetadata) return undefined
  if (!known.has(sessionMetadata)) {
    const items = linkedItems({ sessionMetadata })
    known.set(
      sessionMetadata,
      items.length > 0 ? linkedItemBadges(items) : undefined,
    )
  }
  return known.get(sessionMetadata)
}
