/**
 * The chats with a Stop still going out: until the harness has held the queue,
 * or, with an older one, until the queued messages are back (`stop-queued`).
 *
 * Kept per chat, not per view: a chat open twice, or closed and opened again,
 * must not send in between either. What is sent before the stop is out is
 * stopped with the rest.
 */
const goingOut = new Set<string>()
const listeners = new Set<() => void>()

const tell = () => {
  for (const listener of [...listeners]) listener()
}

export function isStopGoingOut(conversationId: string): boolean {
  return goingOut.has(conversationId)
}

export function beginStop(conversationId: string): void {
  goingOut.add(conversationId)
  tell()
}

export function endStop(conversationId: string): void {
  goingOut.delete(conversationId)
  tell()
}

/** For `useSyncExternalStore`. */
export function onStopGoingOut(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
