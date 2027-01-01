/**
 * The chats this page really shows, by the panel that shows each: a panel
 * behind another tab, or a phone's under its list, shows none.
 */
import { useLayoutEffect, useMemo, useSyncExternalStore } from 'react'

const panels = new Map<symbol, string>()
const listeners = new Set<() => void>()
const NONE: ReadonlySet<string> = new Set()
let shown = NONE

function tell(): void {
  const next = new Set(panels.values())
  if (next.size === shown.size && [...next].every((id) => shown.has(id))) return
  shown = next
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export const useShownChats = (): ReadonlySet<string> =>
  useSyncExternalStore(
    subscribe,
    () => shown,
    () => NONE,
  )

/** Says that a panel shows this chat; `null` while it shows none. */
export function useShowsChat(chatId: string | null): void {
  // Before the paint, or a chat in sight would have a row for a moment.
  useLayoutEffect(() => {
    if (!chatId) return
    const panel = Symbol(chatId)
    panels.set(panel, chatId)
    tell()
    return () => {
      panels.delete(panel)
      tell()
    }
  }, [chatId])
}

/**
 * Every chat on screen, for a panel that shows `chatId`: what another panel
 * shows was looked at as well. Its own is in from the first draw.
 */
export function useChatsOnScreen(chatId: string | null): ReadonlySet<string> {
  useShowsChat(chatId)
  const all = useShownChats()
  return useMemo(
    () => (chatId && !all.has(chatId) ? new Set([...all, chatId]) : all),
    [chatId, all],
  )
}
