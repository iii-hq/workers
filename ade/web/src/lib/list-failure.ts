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

/** Said by name; the rest of them is counted. */
const NAMED = 3
let stayed: { title: string; why: string }[] = []

/**
 * An undo left a chat as it is, because of what happened to it since. The
 * chats of one undo are told together, as they come one right after the other.
 */
export function tellStayed(title: string, why: string): void {
  if (stayed.length === 0)
    queueMicrotask(() => {
      stayed = []
    })
  stayed = [...stayed, { title, why }]
  const more = stayed.length - NAMED
  tellListFailure(
    stayed.length === 1
      ? `“${title}” stays as it is: ${why}.`
      : `${stayed.length} chats stay as they are: ${stayed
          .slice(0, NAMED)
          .map((chat) => `“${chat.title}” (${chat.why})`)
          .join(', ')}${more > 0 ? ` and ${more} more` : ''}.`,
  )
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

const read = () => failure

export function useListFailure(): string | null {
  return useSyncExternalStore(subscribe, read, () => null)
}
