import { type LinkReading, linkedItems, withReadings } from '@/lib/linked-items'
import type { Conversation } from '@/types/chat'
import type { ConversationBadges } from './conversation-thread'
import { linkedItemBadges } from './LinkedItemBadges'

const NONE: readonly LinkReading[] = []

const known = new WeakMap<
  object,
  { readings: readonly LinkReading[]; badges: ConversationBadges | undefined }
>()

/**
 * The badges of what a chat itself is linked to: its metadata names the items,
 * and `linkReadings` say how they stand. The links of a tree are on its root,
 * so a sub-agent's row does not repeat them under it.
 *
 * A chat can have a hundred links and is a new object with every few words of
 * a reply, so they are made again only when one of the two is another.
 */
export function conversationBadges({
  sessionMetadata,
  linkReadings: readings = NONE,
}: Pick<Conversation, 'sessionMetadata' | 'linkReadings'>):
  | ConversationBadges
  | undefined {
  if (!sessionMetadata) return undefined
  const made = known.get(sessionMetadata)
  if (made?.readings === readings) return made.badges
  const items = withReadings(linkedItems({ sessionMetadata }), readings)
  const badges = items.length > 0 ? linkedItemBadges(items) : undefined
  known.set(sessionMetadata, { readings, badges })
  return badges
}
