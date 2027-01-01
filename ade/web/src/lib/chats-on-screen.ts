/**
 * The chats this window shows right now. A chat view that is mounted but
 * scrolled out of sight (the next pane on a phone) doesn't count.
 */

import { type RefObject, useEffect } from 'react'

const shown = new Map<symbol, string>()
const listeners = new Set<() => void>()

/** Until the returned function is called. */
export function markChatOnScreen(id: string): () => void {
  const key = Symbol(id)
  const tell = () => {
    for (const listener of listeners) listener()
  }
  shown.set(key, id)
  tell()
  return () => {
    if (shown.delete(key)) tell()
  }
}

export function chatsOnScreen(): string[] {
  return [...new Set(shown.values())].sort()
}

export function subscribeChatsOnScreen(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** `id` counts while `view` is in sight. */
export function useChatOnScreen(
  id: string,
  view: RefObject<HTMLElement | null>,
): void {
  useEffect(() => {
    const element = view.current
    if (!element || typeof IntersectionObserver === 'undefined')
      return markChatOnScreen(id)
    let leave: (() => void) | undefined
    const observer = new IntersectionObserver((entries) => {
      const inSight = entries.at(-1)?.isIntersecting === true
      if (inSight) leave ??= markChatOnScreen(id)
      else {
        leave?.()
        leave = undefined
      }
    })
    observer.observe(element)
    return () => {
      observer.disconnect()
      leave?.()
    }
  }, [id, view])
}
