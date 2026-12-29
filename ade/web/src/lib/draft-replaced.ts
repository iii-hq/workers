/**
 * A chat's draft that changed from outside its composer. An open composer
 * holds its text itself, so it has to start over with the new one.
 */
const listeners = new Map<string, Set<() => void>>()

export function onDraftReplaced(id: string, refill: () => void): () => void {
  const all = listeners.get(id) ?? new Set()
  listeners.set(id, all.add(refill))
  return () => {
    all.delete(refill)
    if (all.size === 0) listeners.delete(id)
  }
}

export function draftReplaced(id: string): void {
  for (const refill of [...(listeners.get(id) ?? [])]) refill()
}
