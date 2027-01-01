import { useEffect } from 'react'
import { connectChatListArrangement } from '@/lib/chat-list-arrangement'
import { getIiiClient } from '@/lib/iii-client'
import { connectPinnedConversations } from '@/lib/pinned-conversations'

/** Pins, order and archive follow the engine while a chat list is on screen. */
export function useChatListInEngine(live: boolean): void {
  useEffect(() => {
    if (!live) return
    let left = false
    let offs: (() => void)[] = []
    getIiiClient()
      .then((client) => {
        if (left) return
        offs = [
          connectPinnedConversations(client),
          connectChatListArrangement(client),
        ]
      })
      .catch(() => {})
    return () => {
      left = true
      for (const off of offs) off()
    }
  }, [live])
}
