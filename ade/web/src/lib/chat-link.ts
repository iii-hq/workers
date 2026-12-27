/**
 * Links to a chat and to one message in it: the chat's own address
 * (`#/chat/<session id>`), with `?message=<entry id>` for a message. A link
 * opens on the engine it was copied from and gives nobody access to it.
 */

import {
  chatMessageFromHash,
  chatWindowFromHash,
  hashForChatWindow,
  replaceHash,
} from '@/hooks/use-hash-route'
import { chatWindowSession } from '@/lib/chat-window-identity'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import { requestChatMessageFocus } from '@/lib/trace-links'

export function chatLink(sessionId: string, entryId?: string): string {
  const { origin, pathname } = window.location
  return `${origin}${pathname}${hashForChatWindow(sessionId, entryId)}`
}

/** The link to a message on screen, or `null` while it isn't in the transcript yet. */
export function messageLink(
  sessionId: string | undefined,
  messageId: string,
): string | null {
  const entryId = entryIdOfMessage(messageId)
  return sessionId && entryId.startsWith('e_')
    ? chatLink(sessionId, entryId)
    : null
}

/**
 * Go to the message the address names, at the start and when the same chat's
 * address changes. The address then names the chat alone: a reload keeps the
 * reader's place, and the same link works again.
 */
export function followMessageLinks(): () => void {
  const land = () => {
    const { hash } = window.location
    const sessionId = chatWindowFromHash(hash)
    const entryId = chatMessageFromHash(hash)
    if (!sessionId || !entryId || sessionId !== chatWindowSession()) return
    replaceHash(hashForChatWindow(sessionId))
    requestChatMessageFocus({ sessionId, entryId })
  }
  land()
  window.addEventListener('hashchange', land)
  return () => window.removeEventListener('hashchange', land)
}
