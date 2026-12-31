import { useMemo, useSyncExternalStore } from 'react'
import { onFolderSetups } from '@/lib/chat-folder-setup'
import { onChatStarts } from '@/lib/chat-start'
import { onHeldMessages } from '@/lib/held-message'
import { listedRows, startingKey } from '@/lib/starting-rows'
import type { Conversation } from '@/types/chat'

function subscribe(listener: () => void): () => void {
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
  const read = () => startingKey(conversations)
  const key = useSyncExternalStore(subscribe, read, read)
  return useMemo(() => {
    // It says when a start changed.
    void key
    return listedRows(conversations)
  }, [conversations, key])
}
