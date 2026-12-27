/**
 * The chats with a Stop still going out: it takes the queued messages back
 * first (`stop-queued`), and while the connection is down it waits for that.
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
