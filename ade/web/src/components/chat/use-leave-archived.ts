import { useCallback, useRef } from 'react'
import type { GoOn } from './use-go-on'

/** A chat is on its way into the archive. */
export type ChatArchiving = (
  id: string,
  /** Whether it stays in the list, because the engine would not take it. */
  refused: Promise<boolean>,
  /** The main chats as the list shows them, for the one to open next. */
  order: readonly string[],
) => void

/** Goes on from chats that are archived. Those of one click are one move. */
export function useLeaveArchived(goOn: GoOn): ChatArchiving {
  const together = useRef<Map<string, Promise<boolean>> | null>(null)
  return useCallback(
    (id, refused, order) => {
      if (together.current) {
        together.current.set(id, refused)
        return
      }
      const leaving = new Map([[id, refused]])
      together.current = leaving
      queueMicrotask(() => {
        together.current = null
        goOn(leaving, order)
      })
    },
    [goOn],
  )
}
