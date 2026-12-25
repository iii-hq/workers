/**
 * Something a chat's own window has no place for. The window turns into the
 * main one for it, and it waits in sessionStorage for the page that boots
 * there.
 */

import {
  chatWindowFromHash,
  pushHash,
  replaceHash,
} from '@/hooks/use-hash-route'
import type { ChatDialog } from '@/lib/chat-requests'
import { leaveWindow } from '@/lib/chat-window-leaving'

export type ChatWindowTarget =
  | { kind: 'chat'; id: string }
  /** The chat pane with one of its dialogs (New chat, Add project). */
  | { kind: 'dialog'; dialog: ChatDialog }

const NEXT_KEY = 'iii-chat-window-next'

function keepTargetForReload(target: ChatWindowTarget): void {
  try {
    window.sessionStorage.setItem(NEXT_KEY, JSON.stringify(target))
  } catch {
    // Storage blocked: the main window opens as it was.
  }
}

/**
 * Turn this window into another one, once nothing gets lost by it: `hash` is
 * a chat's or the main window's. Back leads from one chat to the one before.
 */
export function becomeWindow(
  hash: string,
  next?: ChatWindowTarget,
): Promise<boolean> {
  return leaveWindow(() => {
    if (next) keepTargetForReload(next)
    if (chatWindowFromHash(hash) === null) replaceHash(hash)
    else pushHash(hash)
    window.location.reload()
  })
}

function parseTarget(value: unknown): ChatWindowTarget | null {
  if (!value || typeof value !== 'object') return null
  const raw = value as Record<string, unknown>
  if (raw.kind === 'chat' && typeof raw.id === 'string' && raw.id)
    return { kind: 'chat', id: raw.id }
  if (
    raw.kind === 'dialog' &&
    (raw.dialog === 'new-chat' || raw.dialog === 'add-project')
  )
    return { kind: 'dialog', dialog: raw.dialog }
  return null
}

/** Read once and gone: a later reload opens the window as it is. */
export function takeTargetAfterReload(): ChatWindowTarget | null {
  try {
    const raw = window.sessionStorage.getItem(NEXT_KEY)
    if (!raw) return null
    window.sessionStorage.removeItem(NEXT_KEY)
    return parseTarget(JSON.parse(raw))
  } catch {
    return null
  }
}
