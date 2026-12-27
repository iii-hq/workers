import { useSyncExternalStore } from 'react'

/**
 * The chats whose next message keeps the full history (a click on the
 * composer's "Compact" turned it to "Keep"). Kept for the tab, not in the
 * chat's view, which goes away when the person looks at another chat.
 */
const kept = new Set<string>()
const listeners = new Set<() => void>()

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function setKeepsHistory(sessionId: string, keep: boolean): void {
  if (kept.has(sessionId) === keep) return
  if (keep) kept.add(sessionId)
  else kept.delete(sessionId)
  for (const listener of listeners) listener()
}

export function useKeepsHistory(sessionId: string): boolean {
  const read = () => kept.has(sessionId)
  return useSyncExternalStore(subscribe, read, read)
}
