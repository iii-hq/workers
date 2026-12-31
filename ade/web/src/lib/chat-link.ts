/**
 * Links to a chat and to one message in it: the chat's own address
 * (`#/chat/<session id>`), with `?message=<entry id>` for a message. A link
 * names no engine, so it opens on the one its tab is on, and it gives nobody
 * access to the chat.
 */

import { createContext } from 'react'
import {
  chatMessageFromHash,
  chatWindowFromHash,
  hashForChatWindow,
  replaceHash,
} from '@/hooks/use-hash-route'
import { chatWindowSession } from '@/lib/chat-window-identity'
import { openMentionSession } from '@/lib/mentions/open-session'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import {
  clearChatMessageFocus,
  requestChatMessageFocus,
} from '@/lib/trace-links'

/** The chat whose messages have links. `null` in a side chat, which opens
 *  only from its chat's side panel, and in a chat that isn't saved yet. */
export const LinkedChatContext = createContext<string | null>(null)

export function chatLink(sessionId: string, entryId?: string): string {
  const { origin, pathname } = window.location
  return `${origin}${pathname}${hashForChatWindow(sessionId, entryId)}`
}

export interface LinkedChat {
  sessionId: string
  entryId?: string
}

/** What a link of this console names; `null` for any other address. */
export function chatFromLink(href: string): LinkedChat | null {
  if (typeof window === 'undefined') return null
  const { origin, pathname } = window.location
  const hash = href.slice(href.indexOf('#'))
  if (!href.startsWith(`${origin}${pathname}#`)) return null
  const sessionId = chatWindowFromHash(hash)
  if (!sessionId) return null
  return { sessionId, entryId: chatMessageFromHash(hash) ?? undefined }
}

/** Opens the chat a link names, at its message; false where no chat can be shown. */
export function openLinkedChat(chat: LinkedChat): boolean {
  const { sessionId, entryId } = chat
  // First the request: opening may turn this window into that chat's, and
  // its address is what tells the new page.
  const request = entryId
    ? requestChatMessageFocus({ sessionId, entryId })
    : null
  if (openMentionSession(sessionId)) return true
  if (request) clearChatMessageFocus(request.id)
  return false
}

/** Builds the link to a message; `null` while it isn't in the transcript yet. */
export function messageLink(
  sessionId: string | null,
  messageId: string,
): (() => string) | null {
  const entryId = entryIdOfMessage(messageId)
  return sessionId && entryId.startsWith('e_')
    ? () => chatLink(sessionId, entryId)
    : null
}

/** Go to the message the address names, at the start and when the open chat's address changes. */
export function followMessageLinks(): () => void {
  const land = () => {
    const { hash } = window.location
    const sessionId = chatWindowFromHash(hash)
    const entryId = chatMessageFromHash(hash)
    if (!sessionId || !entryId || sessionId !== chatWindowSession()) return
    requestChatMessageFocus({ sessionId, entryId })
  }
  // After every other listener: one of them may take the change back (unsaved settings).
  const onHashChange = () => window.setTimeout(land)
  land()
  window.addEventListener('hashchange', onHashChange)
  return () => window.removeEventListener('hashchange', onHashChange)
}

/** The message was reached, or isn't there: the address names the chat alone
 *  again, so a reload doesn't jump and the same link works once more. */
export function leaveMessageAddress(sessionId: string, entryId: string): void {
  // Another address may be waiting for this page to be left.
  const { hash } = window.location
  if (chatWindowFromHash(hash) !== sessionId) return
  if (chatMessageFromHash(hash) !== entryId) return
  replaceHash(hashForChatWindow(sessionId))
}
