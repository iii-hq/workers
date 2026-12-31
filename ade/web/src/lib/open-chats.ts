import { useLayoutEffect } from 'react'

/** The chats this window has open, with how many panes show each. */
const open = new Map<string, number>()

export const isChatOpen = (id: string): boolean => open.has(id)

/** A chat's view says that it is there. */
export function useOpenChat(id: string): void {
  useLayoutEffect(() => {
    open.set(id, (open.get(id) ?? 0) + 1)
    return () => {
      const left = (open.get(id) ?? 1) - 1
      if (left > 0) open.set(id, left)
      else open.delete(id)
    }
  }, [id])
}
