import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { IIIConnectionState } from '@/lib/iii-client'
import { isSavedChat, savedMessages } from '@/lib/saved-copy/chat'
import {
  isSavedCopyDoubted,
  onSavedCopyDoubt,
  writeSavedCopy,
} from '@/lib/saved-copy/current'
import { useSavedCopyOn } from '@/lib/saved-copy/setting'
import type { SavedCopy } from '@/lib/saved-copy/store'
import type { Conversation, Message } from '@/types/chat'

/** At most this often. */
const SAVE_EVERY_MS = 2_000

/**
 * Keeps the end of each chat that is on screen, and says where the ends from
 * the last visit may be read: `null` once that isn't sure any more. A chat
 * whose agent is working is saved when it is done.
 */
export function useSavedChats({
  copy,
  listed,
  connectionState,
  conversations,
}: {
  /** What `useSavedChatList` was allowed to show. */
  copy: SavedCopy | null
  /** The engine has answered with its own list. */
  listed: boolean
  connectionState: IIIConnectionState
  conversations: readonly Conversation[]
}): SavedCopy | null {
  const on = useSavedCopyOn()
  const doubted = useSyncExternalStore(onSavedCopyDoubt, isSavedCopyDoubted)

  // Until the list is there every change of the connection asks the address
  // again. After that nobody does, and another project may have it.
  const [listedOnce, setListedOnce] = useState(false)
  const [lost, setLost] = useState(false)
  if (listed && !listedOnce) setListedOnce(true)
  if (listedOnce && connectionState !== 'connected' && !lost) setLost(true)

  const latest = useRef(conversations)
  latest.current = conversations
  const saved = useRef(new Map<string, readonly Message[]>())
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  useEffect(() => {
    if (!on) saved.current.clear()
    const waits = (conversation: Conversation) =>
      isSavedChat(conversation) &&
      conversation.hydrated !== false &&
      conversation.status !== 'working' &&
      // Empty is news only of a chat that wasn't: its one message failed.
      (conversation.messages.length > 0 ||
        saved.current.has(conversation.id)) &&
      saved.current.get(conversation.id) !== conversation.messages
    if (!on || !listed || timer.current || !conversations.some(waits)) return
    timer.current = setTimeout(() => {
      timer.current = null
      const now = Date.now()
      for (const { id, messages } of latest.current.filter(waits)) {
        // Asked for once; what was refused is asked for at the next change.
        saved.current.set(id, messages)
        let written = false
        void writeSavedCopy(async (copy) => {
          written = await copy.writeChat(id, savedMessages(messages), now)
        }).then(() => {
          if (!written && saved.current.get(id) === messages)
            saved.current.delete(id)
        })
      }
    }, SAVE_EVERY_MS)
  }, [on, listed, conversations])
  useEffect(() => {
    // An answer that is taken back was somebody's who is gone.
    if (listed || !timer.current) return
    clearTimeout(timer.current)
    timer.current = null
  }, [listed])
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current)
      timer.current = null
    },
    [],
  )

  return on && !lost && !doubted ? copy : null
}
