/**
 * Something a chat's own window has no place for: the main window shows it.
 * When this window turns into the main one instead, it waits in
 * sessionStorage for the page that boots there.
 */

import {
  chatWindowFromHash,
  pushHash,
  replaceHash,
} from '@/hooks/use-hash-route'
import type { ChatDialog } from '@/lib/chat-requests'
import { leaveWindow } from '@/lib/chat-window-leaving'
import { isValidScreen, type TabScreen } from '@/lib/workspace-tabs'

export type ChatWindowTarget =
  /** `entryId`: the message to go to in it. */
  | { kind: 'chat'; id: string; entryId?: string }
  /** The chat pane with one of its dialogs (New chat, Add project). */
  | { kind: 'dialog'; dialog: ChatDialog }
  /** `search`: the worker the Workers page opens on. */
  | { kind: 'screen'; screen: TabScreen; search?: string }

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

/** A target another window or an earlier page left, or `null` if it is none. */
export function parseTarget(value: unknown): ChatWindowTarget | null {
  if (!value || typeof value !== 'object') return null
  const raw = value as Record<string, unknown>
  if (raw.kind === 'chat' && typeof raw.id === 'string' && raw.id)
    return {
      kind: 'chat',
      id: raw.id,
      ...(typeof raw.entryId === 'string' ? { entryId: raw.entryId } : {}),
    }
  if (
    raw.kind === 'dialog' &&
    (raw.dialog === 'new-chat' || raw.dialog === 'add-project')
  )
    return { kind: 'dialog', dialog: raw.dialog }
  if (raw.kind === 'screen' && isValidScreen(raw.screen))
    return {
      kind: 'screen',
      screen: raw.screen,
      ...(typeof raw.search === 'string' ? { search: raw.search } : {}),
    }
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
