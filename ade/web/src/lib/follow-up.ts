import { useSyncExternalStore } from 'react'
import {
  bindingMatchesEvent,
  type Platform,
  shortcutPlatform,
} from '@/lib/keybindings/bindings'
import type { SendKey } from '@/lib/send-key'

/**
 * What a message does that is sent while the agent works:
 *
 *   - `steer` joins the running turn, at the agent's next step.
 *   - `queue` waits until the turn has ended, and gets one of its own.
 *
 * Per browser, like the send key. The other one is a chord away for a single
 * message.
 */
export type FollowUp = 'steer' | 'queue'

export const DEFAULT_FOLLOW_UP: FollowUp = 'steer'

const KEY = 'iii-follow-up'
const CHANGE_EVENT = 'iii:follow-up'

/** The chord that does the opposite for one message. Whoever sends with
 *  Mod+Enter adds Shift. */
export function oppositeBinding(sendKey: SendKey): string {
  return sendKey === 'mod-enter' ? 'Mod+Shift+Enter' : 'Mod+Enter'
}

export function isOppositeEvent(
  sendKey: SendKey,
  event: KeyboardEvent | React.KeyboardEvent,
  platform: Platform = shortcutPlatform(),
): boolean {
  return bindingMatchesEvent(oppositeBinding(sendKey), event, platform)
}

/** Whether a message waits for the end of the turn. */
export function waitsForTurn(followUp: FollowUp, opposite = false): boolean {
  return (followUp === 'queue') !== opposite
}

export function loadFollowUp(): FollowUp {
  try {
    return localStorage.getItem(KEY) === 'queue' ? 'queue' : DEFAULT_FOLLOW_UP
  } catch {
    return DEFAULT_FOLLOW_UP
  }
}

export function saveFollowUp(followUp: FollowUp): void {
  try {
    localStorage.setItem(KEY, followUp)
  } catch {
    // best-effort persistence; this tab still follows the choice
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useFollowUp(): FollowUp {
  return useSyncExternalStore(subscribe, loadFollowUp, () => DEFAULT_FOLLOW_UP)
}
