import { useMemo, useSyncExternalStore } from 'react'
import { onFolderSetups } from '@/lib/chat-folder-setup'
import { onChatStarts } from '@/lib/chat-start'
import { heldTextByChat, onHeldMessages } from '@/lib/held-message'
import { listedRows, startingKey } from '@/lib/starting-rows'
import type { Conversation } from '@/types/chat'

/** Hear when a start, or a message held for one, changed. */
export function onStartingRows(listener: () => void): () => void {
  const off = [
    onChatStarts(listener),
    onFolderSetups(listener),
    onHeldMessages(listener),
  ]
  return () => {
    for (const stop of off) stop()
  }
}

/** The chats the sidebar lists, with those that are starting or could not. */
export function useListedRows(
  conversations: readonly Conversation[],
): Conversation[] {
  const held = useSyncExternalStore(
    onHeldMessages,
    heldTextByChat,
    heldTextByChat,
  )
  const read = () => startingKey(conversations)
  const key = useSyncExternalStore(onStartingRows, read, read)
  return useMemo(() => {
    // It says when a start changed.
    void key
    return listedRows(conversations, held)
  }, [conversations, key, held])
}
