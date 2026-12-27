import { useSyncExternalStore } from 'react'
import type { Message } from '@/types/chat'

/**
 * Fresh sessions (`/clear`). The chat waits for its next message, and only
 * right before that one does the harness get its `/clear`. Kept for the page,
 * not saved: until then nothing has happened, and a reload forgets it.
 */
const armed = new Set<string>()
/** The chats whose `/clear` is on its way to the harness. */
const starting = new Map<string, Promise<void>>()
const listeners = new Set<() => void>()

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Has the next message of the chat start a fresh session, or not any more. */
export function armFreshSession(conversationId: string, on = true): void {
  if (on) armed.add(conversationId)
  else armed.delete(conversationId)
  for (const listener of listeners) listener()
}

/** Whether a message sent now belongs to a fresh session. */
export function startsFreshSession(conversationId: string): boolean {
  return armed.has(conversationId) || starting.has(conversationId)
}

/**
 * Starts the one the chat waits for with `clear`, and answers whether it did.
 * A second message sent meanwhile waits for the same one, and fails with it.
 * After a failure the chat waits for its next message again.
 */
export async function startFreshSession(
  conversationId: string,
  clear: () => Promise<void>,
): Promise<boolean> {
  const onItsWay = starting.get(conversationId)
  if (onItsWay) {
    await onItsWay
    return true
  }
  if (!armed.has(conversationId)) return false
  armFreshSession(conversationId, false)
  const going = clear()
  starting.set(conversationId, going)
  try {
    await going
    return true
  } catch (error) {
    armFreshSession(conversationId)
    throw error
  } finally {
    starting.delete(conversationId)
  }
}

export function resetFreshSessionsForTests(): void {
  armed.clear()
  starting.clear()
}

/** What the agent may know: the messages since the last fresh session. */
export function sinceFresh(messages: readonly Message[]): Message[] {
  let from = 0
  messages.forEach((message, at) => {
    if (message.role === 'system' && message.cleared) from = at + 1
  })
  return messages.slice(from)
}

/** Whether anything was said since then, or ever. */
export function saidSinceFresh(messages: readonly Message[]): boolean {
  return sinceFresh(messages).some(
    ({ role }) => role === 'user' || role === 'assistant',
  )
}

export function useFreshSessionArmed(conversationId: string): boolean {
  return useSyncExternalStore(
    subscribe,
    () => armed.has(conversationId),
    () => false,
  )
}
