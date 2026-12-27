import { useEffect, useRef } from 'react'
import { endSetup, resumesSetup } from '@/lib/chat-folder-setup'
import { isChatStarting } from '@/lib/chat-start'
import { heldFiles } from '@/lib/held-message'

/**
 * Goes on with a chat whose page was reloaded while its first message waited
 * for its worktree: `send` takes the message out of the composer, where a
 * reload brings it back, and sends it again. The worktree is the same one.
 * False when it is no longer there as it was: then it waits for the person.
 */
export function useResumedSetup(
  /** Null while the chat can't send, or has started. */
  chatId: string | null,
  send: () => boolean,
): void {
  const latest = useRef(send)
  latest.current = send
  useEffect(() => {
    if (chatId === null) return
    let open = true
    void (async () => {
      if (!(await resumesSetup(chatId))) return
      // They stand in the composer once the browser has read them.
      await heldFiles(chatId)
      await new Promise((resolve) => setTimeout(resolve))
      if (!open || isChatStarting(chatId)) return
      if (!latest.current()) endSetup(chatId)
    })()
    return () => {
      open = false
    }
  }, [chatId])
}
