/**
 * Whether this browser window is one chat's own (`#/chat/<session id>`), and
 * which. Settled once, at the first question, from the address the page
 * booted on: opening settings swaps the hash without making the window
 * another one, and an address that names another shell reloads (`main.tsx`).
 */

import { chatWindowFromHash, shellForHash } from '@/hooks/use-hash-route'

const NAME_PREFIX = 'iii-chat-'

/** The browser window name of a chat's own window, which `window.open` finds it by. */
export function chatWindowName(sessionId: string): string {
  return `${NAME_PREFIX}${sessionId}`
}

let own: string | null | undefined

/**
 * The window's name follows its address, so that a window that moved on to
 * another chat is found under that one. It also survives a reload, which is
 * how a window reloaded with settings open is still the chat's.
 */
function settle(): string | null {
  if (typeof window === 'undefined') return null
  const named = window.name.startsWith(NAME_PREFIX)
    ? window.name.slice(NAME_PREFIX.length)
    : ''
  const { hash } = window.location
  const id =
    chatWindowFromHash(hash) ?? (shellForHash(hash) === null ? named : '')
  if (id) window.name = chatWindowName(id)
  else if (named) window.name = ''
  return id || null
}

/** The chat this window is for, or `null` in a main window. */
export function chatWindowSession(): string | null {
  if (own === undefined) own = settle()
  return own
}

/** Test seam: settle again from the address, or be told. */
export function setChatWindowSessionForTests(id?: string | null): void {
  own = id
}
