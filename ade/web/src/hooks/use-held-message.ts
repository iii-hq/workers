import { useEffect, useRef, useSyncExternalStore } from 'react'
import {
  goingMessage,
  type HasMessage,
  onHeldMessages,
  takeHeldMessage,
} from '@/lib/held-message'
import type { Attachment, UserMessage } from '@/types/chat'

export interface HeldBack {
  text: string
  attachments: Attachment[]
  /** It was on its way when the page was reloaded. */
  unsure: boolean
}

/** The chat's first message while it goes out, in whichever view. */
export function useGoingMessage(chatId: string): UserMessage | undefined {
  const read = () => goingMessage(chatId)
  return useSyncExternalStore(onHeldMessages, read, read)
}

/** The first message of an open chat that a reload kept from going out. */
export function useHeldMessage(
  /** Null for a view that takes none. */
  chatId: string | null,
  now: { hasMessage?: HasMessage; onBack: (message: HeldBack) => void },
): void {
  const latest = useRef(now)
  latest.current = now
  useEffect(() => {
    if (chatId === null) return
    let open = true
    // A turn later: the chat around it takes text back once it is mounted.
    queueMicrotask(async () => {
      if (!open) return
      // This chat's: another one may be open once the files are read.
      const { hasMessage, onBack } = latest.current
      const held = await takeHeldMessage(chatId, hasMessage)
      if (held) onBack(held)
    })
    return () => {
      open = false
    }
  }, [chatId])
}
