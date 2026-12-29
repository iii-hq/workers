import { useSyncExternalStore } from 'react'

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

/**
 * Chats whose draft may just have been sent from another device: a send from
 * here waits until that is clear (`useDraftAfterBreak`).
 */
const unclear = new Set<string>()
const watchers = new Set<() => void>()

export function setDraftUnclear(id: string, isUnclear: boolean): void {
  if (unclear.has(id) === isUnclear) return
  if (isUnclear) unclear.add(id)
  else unclear.delete(id)
  for (const watcher of [...watchers]) watcher()
}

const watch = (watcher: () => void) => {
  watchers.add(watcher)
  return () => {
    watchers.delete(watcher)
  }
}

export function useDraftUnclear(id: string): boolean {
  const read = () => unclear.has(id)
  return useSyncExternalStore(watch, read, read)
}
