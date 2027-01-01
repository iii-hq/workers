import { archiveChat } from '@/lib/chat-list-arrangement'
import { unpinConversation } from '@/lib/pinned-conversations'

type Listener = (chatId: string, archive?: () => void) => void

const hosts: Listener[] = []

/** An archived chat leaves Pinned too: it is out of the way. */
export function archiveNow(chatId: string): void {
  unpinConversation(chatId)
  archiveChat(chatId, true)
}

/**
 * Archive a chat as the person asked for it in the list. The host, the one
 * mounted last, first looks whether its project has a script for the end; it
 * stays when the list leaves the screen. `archive` is the list's own way, which
 * offers to take it back.
 */
export function requestArchiveChat(chatId: string, archive?: () => void): void {
  const host = hosts.at(-1)
  if (host) host(chatId, archive)
  else if (archive) archive()
  else archiveNow(chatId)
}

export function onArchiveChatRequest(listener: Listener): () => void {
  hosts.push(listener)
  return () => {
    const index = hosts.lastIndexOf(listener)
    if (index !== -1) hosts.splice(index, 1)
  }
}
