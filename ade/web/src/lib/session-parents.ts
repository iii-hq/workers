/**
 * Which conversation each sub-agent and side chat is part of.
 *
 * The workspace draws their panels beside that conversation
 * (`lib/chat-panels-view.ts`), but it runs above `ConversationsProvider`, which
 * knows the sessions. So the provider publishes the links here.
 */

import { useSyncExternalStore } from 'react'

export interface SessionLink {
  /** The conversation it is part of. */
  parent: string
  /** When it was started, epoch ms: parts of one chat stand in this order. */
  since: number
}

/** `undefined` for a conversation of its own, and one nobody knows yet. */
export type PartOf = (id: string) => SessionLink | undefined

/** Compares the parts of a chat, in the order they were started. */
export function inOrderStarted(
  partOf: PartOf | undefined,
): (a: string, b: string) => number {
  const since = (id: string) => partOf?.(id)?.since ?? 0
  return (a, b) => since(a) - since(b) || (a < b ? -1 : 1)
}

let links: ReadonlyMap<string, SessionLink> = new Map()
let partOf: PartOf = () => undefined
const listeners = new Set<() => void>()

export function publishSessionParents(
  sessions: readonly { id: string; parent?: string; since: number }[],
): void {
  const next = new Map<string, SessionLink>()
  for (const { id, parent, since } of sessions)
    if (parent) next.set(id, { parent, since })
  // Conversations change with every message, their links hardly ever.
  const same = ([id, link]: [string, SessionLink]) => {
    const known = links.get(id)
    return known?.parent === link.parent && known.since === link.since
  }
  if (next.size === links.size && [...next].every(same)) return
  links = next
  partOf = (id) => next.get(id)
  for (const listener of [...listeners]) listener()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function sessionPartOf(): PartOf {
  return partOf
}

/** Another function once a link has changed. */
export function useSessionPartOf(): PartOf {
  return useSyncExternalStore(subscribe, sessionPartOf, sessionPartOf)
}
