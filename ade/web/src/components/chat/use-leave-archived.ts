import { useCallback, useEffect, useRef } from 'react'
import { asleepChats, mainChatOf } from '@/lib/chat-snooze'
import { nextAwakeChat } from '@/lib/next-chat'
import type { Conversation } from '@/types/chat'

/** A chat is on its way into the archive. Once the call is back, `done` has a
 *  way to ask whether the chat is there: an undo can still take it out. */
export type ChatArchiving = (
  id: string,
  done: Promise<() => boolean>,
  /** The main chats as the list shows them, for the one to open next. */
  order: readonly string[],
) => void

/**
 * Archiving the chat that is open goes on to the next one, as snoozing it
 * does. Chats archived together are one move, once the last call is back; the
 * open one stays open when its own call failed or was undone meanwhile.
 */
export function useLeaveArchived({
  listed,
  archived,
  inEngine,
  openId,
  onLeave,
}: {
  /** The chats to go on to. */
  listed: readonly Conversation[]
  /** The archive, with what is below its chats. */
  archived: readonly Conversation[]
  /** The engine keeps the archive, so a chat in it is not in the list. */
  inEngine: boolean
  /** The chat that is open beside the list. */
  openId: string | null
  /** The open chat is archived now: open this one, or a new one without. */
  onLeave: (next: string | undefined) => void
}): ChatArchiving {
  const now = { listed, archived, inEngine, openId, onLeave }
  const latest = useRef<typeof now | null>(now)
  useEffect(() => {
    latest.current = now
  })
  // A pane that is gone, as when another workspace is shown, moves nothing.
  useEffect(
    () => () => {
      latest.current = null
    },
    [],
  )
  const together = useRef<{
    order: readonly string[]
    waiting: number
    calls: Map<string, () => boolean>
  } | null>(null)

  return useCallback((id, done, order) => {
    const batch = together.current ?? { order, waiting: 0, calls: new Map() }
    if (!together.current) {
      together.current = batch
      // Together is what one click archives. A later one waits for no other.
      queueMicrotask(() => {
        together.current = null
      })
    }
    batch.waiting += 1
    void done.then((isArchived) => {
      batch.calls.set(id, isArchived)
      batch.waiting -= 1
      if (batch.waiting > 0) return
      const gone = new Set(
        [...batch.calls].filter(([, isThere]) => isThere()).map(([at]) => at),
      )
      if (!latest.current) return
      const { listed, archived, inEngine, openId, onLeave } = latest.current
      if (openId === null) return
      const byId = new Map([...archived, ...listed].map((c) => [c.id, c]))
      const open = byId.get(openId)
      const above = open ? mainChatOf(open, byId).id : openId
      // A kept side chat can be archived by itself where the engine keeps none.
      const main = gone.has(openId) ? openId : above
      if (!gone.has(main)) return
      const there = new Set(listed.map((c) => c.id))
      // Somebody brought it back: a message in it, Unarchive, another device.
      if (inEngine && there.has(main)) return
      const at = Math.max(batch.order.indexOf(main), 0)
      const asleep = asleepChats(listed, Date.now())
      onLeave(
        nextAwakeChat(
          // From the open one on, not from the first that went.
          [...batch.order.slice(at), ...batch.order.slice(0, at)],
          gone,
          (next) => there.has(next) && !asleep.has(next),
        ),
      )
    })
  }, [])
}
