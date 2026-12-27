/**
 * The composers of each chat's open views. A composer reads its draft when it
 * mounts, so a draft changed from outside shows only in one mounted again.
 */
const refills = new Map<string, Set<() => void>>()

/** `refill` mounts one view's composer again; answers how to forget it. */
export function onComposerRefill(chat: string, refill: () => void): () => void {
  const views = refills.get(chat) ?? new Set()
  refills.set(chat, views.add(refill))
  return () => {
    views.delete(refill)
    if (views.size === 0) refills.delete(chat)
  }
}

/** Every open view of `chat` shows the draft as it is now. */
export function refillComposers(chat: string): void {
  for (const refill of refills.get(chat) ?? []) refill()
}
