/**
 * Chats that are starting, or could not, as the sidebar lists them. One
 * without a session is a local draft, which the list leaves out: started in
 * the background, it would be nowhere to be seen with its message.
 */

import { deriveTitle } from '@/hooks/use-conversations'
import { isChatStarting } from '@/lib/chat-start'
import { heldText, isMessageHeld } from '@/lib/held-message'
import type { Conversation } from '@/types/chat'

/** Changes when a row of `listedRows` would. */
export function startingKey(conversations: readonly Conversation[]): string {
  return conversations
    .filter((c) => isChatStarting(c.id) || (c.draft && isMessageHeld(c.id)))
    .map((c) => (isChatStarting(c.id) ? c.id : `${c.id}!${named(c).title}`))
    .join(' ')
}

/** An unsent chat has no name of its own yet: its message says which it is. */
function named(chat: Conversation): Conversation {
  const text = chat.titleManual ? undefined : heldText(chat.id)
  return text?.trim() ? { ...chat, title: deriveTitle(text) } : chat
}

/** Every chat but the unsent ones that hold no message; a starting one works. */
export function listedRows(
  conversations: readonly Conversation[],
): Conversation[] {
  return conversations.flatMap((chat) => {
    const c = chat.draft ? named(chat) : chat
    if (!isChatStarting(c.id)) return c.draft && !isMessageHeld(c.id) ? [] : [c]
    return [{ ...c, status: 'working' }]
  })
}
