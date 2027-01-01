/**
 * Chats that are starting, or could not, as the sidebar lists them. One
 * without a session is a local draft, which the list leaves out: started in
 * the background, it would be nowhere to be seen with its message.
 */

import { deriveTitle } from '@/hooks/use-conversations'
import { folderSetup } from '@/lib/chat-folder-setup'
import { isChatStarting } from '@/lib/chat-start'
import { heldTextByChat, isMessageHeld } from '@/lib/held-message'
import type { Conversation } from '@/types/chat'

/** Changes when a row of `listedRows` would. */
export function startingKey(conversations: readonly Conversation[]): string {
  return conversations
    .filter((c) => isChatStarting(c.id) || (c.draft && isMessageHeld(c.id)))
    .map((c) =>
      isChatStarting(c.id)
        ? `${c.id}${needsDecision(c) ? '?' : ''}`
        : `${c.id}!${named(c).title}`,
    )
    .join(' ')
}

/** An unsent chat has no name of its own yet: its message says which it is. */
function named(chat: Conversation, held = heldTextByChat()): Conversation {
  const text = chat.titleManual ? undefined : held.get(chat.id)
  return text?.trim() ? { ...chat, title: deriveTitle(text) } : chat
}

/** Its worktree failed, and the card in the chat asks how to go on. */
const needsDecision = (chat: Conversation) =>
  folderSetup(chat.id)?.phase === 'failed'

/** Every chat but the unsent ones that hold no message; a starting one works. */
export function listedRows(
  conversations: readonly Conversation[],
  held = heldTextByChat(),
): Conversation[] {
  return conversations.flatMap((chat) => {
    const c = chat.draft ? named(chat, held) : chat
    if (!isChatStarting(c.id)) return c.draft && !held.has(c.id) ? [] : [c]
    return needsDecision(c)
      ? [{ ...c, status: 'error', statusReason: 'worktree setup failed' }]
      : [{ ...c, status: 'working' }]
  })
}
