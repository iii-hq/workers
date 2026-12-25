/**
 * The chat a person sees for a conversation: a sub-agent's and a side chat's
 * belong to the chat they are part of, and so do the tabs they open. The
 * worker files a tab by the same rule (`crates/calling-chat`), so whoever
 * compares a tab's chat with the one on screen resolves the latter here.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { useCallback, useEffect, useSyncExternalStore } from 'react'

/** As far up as the worker looks. */
const MAX_PARENTS = 8

/** Whose part a conversation is never changes, so an answer is kept. */
const answers = new Map<string, string>()
/** Lookups under way, shared by everybody who asks meanwhile. */
const asked = new Map<string, Promise<boolean>>()
/** A failed lookup is tried once more after this long. */
const RETRY_MS = 3_000
const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

interface Session {
  meta?: { metadata?: Record<string, unknown> | null } | null
}

function parentOf(session: Session): string | null {
  const metadata = session.meta?.metadata
  for (const id of [metadata?.parent_session_id, metadata?.side_chat_of])
    if (typeof id === 'string' && id) return id
  return null
}

/** Null when a chat on the way is unknown. */
async function resolve(iii: ExtensionIii, id: string): Promise<string | null> {
  let chat = id
  for (let i = 0; i < MAX_PARENTS; i += 1) {
    const session = await iii.call<Session | null>('session::get', { session_id: chat })
    if (!session) return null
    const parent = parentOf(session)
    if (parent === null) return chat
    chat = parent
  }
  return null
}

/** Look `id` up, once. False when that failed and may work the next time; an
 * unknown chat (an unsent draft) is an answer, though none to keep. */
export function askVisibleChat(iii: ExtensionIii, id: string): Promise<boolean> {
  if (answers.has(id)) return Promise.resolve(true)
  const running = asked.get(id)
  if (running) return running
  const lookup = resolve(iii, id)
    .then((chat) => {
      if (chat !== null) {
        answers.set(id, chat)
        for (const listener of [...listeners]) listener()
      }
      return true
    })
    .catch(() => false)
    .finally(() => asked.delete(id))
  asked.set(id, lookup)
  return lookup
}

/** Look `id` up for as long as somebody shows it: after a failure once more in
 * a moment, and whenever the connection is back. Returns what ends it. */
export function followVisibleChat(iii: ExtensionIii, id: string): () => void {
  let ended = false
  let failed = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const ask = async (retry: boolean) => {
    clearTimeout(timer)
    failed = !(await askVisibleChat(iii, id))
    if (failed && retry && !ended) timer = setTimeout(() => void ask(false), RETRY_MS)
  }
  void ask(true)
  const off = iii.addConnectionStateListener((state) => {
    if (state === 'connected' && failed) void ask(true)
  })
  return () => {
    ended = true
    clearTimeout(timer)
    off()
  }
}

/** What is known of `id` now: its visible chat, else itself. */
export function visibleChatNow(id: string): string {
  return answers.get(id) ?? id
}

/** The visible chat of conversation `id`; `id` itself until that is known. */
export function useVisibleChat(iii: ExtensionIii, id: string | null): string | null {
  useEffect(() => (id ? followVisibleChat(iii, id) : undefined), [iii, id])
  const read = useCallback(() => (id === null ? null : visibleChatNow(id)), [id])
  return useSyncExternalStore(subscribe, read, read)
}

/** The visible chat of each conversation in `ids`, for a list of things from
 * many chats; an id itself until that is known. */
export function useVisibleChats(
  iii: ExtensionIii,
  ids: readonly string[],
): (id: string) => string {
  useEffect(() => {
    for (const id of ids) void askVisibleChat(iii, id)
  }, [iii, ids])
  // An answer never changes, so their number says whether there are new ones.
  const known = useCallback(() => answers.size, [])
  useSyncExternalStore(subscribe, known, known)
  return visibleChatNow
}

/** Test seam. */
export function resetVisibleChats(): void {
  answers.clear()
  asked.clear()
}
