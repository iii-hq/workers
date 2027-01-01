/**
 * Whose page a preview card shows. Cards come from every chat's agents, so
 * the deck keeps the chat on screen in front and names the rest.
 */

import { type ChatPaths, isPartOf } from '../lib/chat-paths'

/** The card is another chat's: not this one's, nor one of its sub-agents' or
 * side chats'. A tab no chat opened is nobody's, without a chat on screen
 * there is nothing to tell apart, and what is not known yet isn't said. */
export function isOtherChats(
  sessionId: string,
  chats: ReadonlyMap<string, string>,
  chat: string | null,
  paths: ChatPaths,
): boolean {
  const from = chats.get(sessionId)
  if (chat === null || from === undefined || !paths.has(from)) return false
  return !isPartOf(from, chat, paths)
}

/** The deck, back to front: other chats' cards behind, then the rest, then a
 * tab that waits for a person, whichever chat's it is, and in front the card
 * the person brought there. */
export function deckOrder(
  order: readonly string[],
  chats: ReadonlyMap<string, string>,
  chat: string | null,
  paths: ChatPaths,
  raised: string | null,
  asking: ReadonlySet<string> = new Set(),
): readonly string[] {
  const rank = (id: string) =>
    id === raised ? 3 : asking.has(id) ? 2 : isOtherChats(id, chats, chat, paths) ? 0 : 1
  return [...order].sort((a, b) => rank(a) - rank(b))
}

/** Whether something is asked that was not before. A request that ended is
 * none, and neither is a tab: it may ask the next thing at once. */
export function asksAnew(before: ReadonlySet<string>, now: readonly string[]): boolean {
  return now.some((request) => !before.has(request))
}
