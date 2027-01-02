/**
 * The unsent chat drafts this window's workspace layout keeps for its columns (`chatDrafts`, see
 * `ScreenPlacement.draft`), as the latest layout read or write saw them. The workspace hook publishes them; a chat
 * column that cannot find its conversation reads its seed here and brings the draft back.
 */
import { useSyncExternalStore } from 'react'
import type { ChatDraftSeed } from '@/lib/workspace-tabs'

let seeds: Readonly<Record<string, ChatDraftSeed>> = {}
const listeners = new Set<() => void>()
/** Drafts that were sent, deleted or discarded in this tab. */
const retired = new Set<string>()

let retire: ((sessionId: string) => void) | null = null

/** The workspace hook's writer that drops one seed from this window's layout. */
export function registerChatDraftRetirer(
  next: ((sessionId: string) => void) | null,
): void {
  retire = next
}

/**
 * The draft became a real session (sent), or its session was deleted: its seed must not bring it back. A no-op when
 * the layout keeps no seed for it.
 */
export function retireChatDraftSeed(sessionId: string): void {
  retired.add(sessionId)
  if (!(sessionId in seeds)) return
  retire?.(sessionId)
  // Gone here at once: the layout only follows a moment later, and a column
  // still showing the draft would bring it back meanwhile.
  publishChatDraftSeeds(seeds)
}

/** A discard was taken back: a column may ask for the draft again. */
export function restoreChatDraftSeed(sessionId: string): void {
  retired.delete(sessionId)
}

export function publishChatDraftSeeds(
  layout: Readonly<Record<string, ChatDraftSeed>>,
): void {
  const next = Object.fromEntries(
    Object.entries(layout).filter(([id]) => !retired.has(id)),
  )
  if (JSON.stringify(next) === JSON.stringify(seeds)) return
  seeds = next
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** The seed for `sessionId`'s column, if the layout keeps one. */
export function useChatDraftSeed(
  sessionId: string | undefined,
): ChatDraftSeed | undefined {
  return useSyncExternalStore(
    subscribe,
    () => (sessionId ? seeds[sessionId] : undefined),
    () => undefined,
  )
}
