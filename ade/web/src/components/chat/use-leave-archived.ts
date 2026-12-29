import { useCallback, useEffect, useRef } from 'react'
import { asleepChats, mainChatOf } from '@/lib/chat-snooze'
import { nextAwakeChat } from '@/lib/next-chat'
import type { Conversation } from '@/types/chat'

/** A chat is on its way into the archive. */
export type ChatArchiving = (
  id: string,
  /** Whether it stays in the list, because the engine would not take it. */
  refused: Promise<boolean>,
  /** The main chats as the list shows them, for the one to open next. */
  order: readonly string[],
) => void

/**
 * Archiving the chat that is open goes on to the next one, as snoozing it
 * does. At once, as the list shows it: pressed again before the engine has
 * answered, the archive key is meant for the next chat and must not bring this
 * one back. Refused, the chat opens again, unless the person has left the one
 * it went on to. Chats archived together are one move.
 */
export function useLeaveArchived({
  listed,
  archived,
  openId,
  onLeave,
}: {
  /** The chats to go on to. */
  listed: readonly Conversation[]
  /** The archive, with what is below its chats. */
  archived: readonly Conversation[]
  /** The chat that is open beside the list. */
  openId: string | null
  /** Open this chat instead, or a new one without. Says which one it is. */
  onLeave: (next: string | undefined) => string
}): ChatArchiving {
  const now = { listed, archived, openId, onLeave }
  const latest = useRef<typeof now | null>(now)
  /** The last move, while its chat is the open one. */
  const move = useRef<{ to: string; shown: boolean } | null>(null)
  useEffect(() => {
    latest.current = now
    if (openId === move.current?.to) move.current.shown = true
    else if (move.current?.shown) move.current = null
  })
  // A pane that is gone, as when another workspace is shown, moves nothing.
  useEffect(
    () => () => {
      latest.current = null
    },
    [],
  )
  const together = useRef<Map<string, Promise<boolean>> | null>(null)

  return useCallback((id, refused, order) => {
    if (together.current) {
      together.current.set(id, refused)
      return
    }
    const leaving = new Map([[id, refused]])
    together.current = leaving
    // Together is what one click archives.
    queueMicrotask(() => {
      together.current = null
      if (!latest.current) return
      const { listed, archived, openId, onLeave } = latest.current
      if (openId === null) return
      const byId = new Map([...archived, ...listed].map((c) => [c.id, c]))
      const open = byId.get(openId)
      const above = open ? mainChatOf(open, byId).id : openId
      // A kept side chat can be archived by itself where the engine keeps none.
      const main = leaving.has(openId) ? openId : above
      const mainRefused = leaving.get(main)
      if (!mainRefused) return
      const there = new Set(listed.map((c) => c.id))
      const at = Math.max(order.indexOf(main), 0)
      const asleep = asleepChats(listed, Date.now())
      const next = nextAwakeChat(
        // From the open one on, not from the first that went.
        [...order.slice(at), ...order.slice(0, at)],
        new Set(leaving.keys()),
        (next) => there.has(next) && !asleep.has(next),
      )
      const mine = { to: onLeave(next), shown: false }
      move.current = mine
      void mainRefused.then((isRefused) => {
        if (isRefused && move.current === mine) latest.current?.onLeave(openId)
      })
    })
  }, [])
}
