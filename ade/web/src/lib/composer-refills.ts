import { flushSync } from 'react-dom'

/**
 * How the composers of each chat's open views take the chat's draft in again,
 * by chat id. A composer reads its draft only when it opens, so whoever puts
 * words back into one from outside has to say so.
 */
export const composerRefills = new Map<string, Set<() => void>>()

/**
 * At once: a key pressed before the composer is replaced would save the old
 * one's text over what was just put back.
 */
export function refillComposers(conversationId: string): void {
  flushSync(() => {
    for (const refill of composerRefills.get(conversationId) ?? []) refill()
  })
}
