import { useSyncExternalStore } from 'react'

/** What could not be done to the chat list, until the person has read it. */
let failure: string | null = null
const listeners = new Set<() => void>()

/** Say it at the foot of the list; `null` takes it away. */
export function tellListFailure(text: string | null): void {
  if (failure === text) return
  failure = text
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

const read = () => failure

export function useListFailure(): string | null {
  return useSyncExternalStore(subscribe, read, () => null)
}
