import { useSyncExternalStore } from 'react'
import { folderSetup, onFolderSetups } from '@/lib/chat-folder-setup'
import {
  isChatStarting,
  isMakingWorktree,
  onChatStarts,
} from '@/lib/chat-start'
import type { FolderSetup } from '@/lib/folder-setup'

/** The chat's first message waits for its worktree, in whichever view. */
export function useChatStarting(chatId: string): boolean {
  const starting = () => isChatStarting(chatId)
  return useSyncExternalStore(onChatStarts, starting, starting)
}

/** The IDE worker makes the chat's worktree right now. */
export function useMakingWorktree(chatId: string): boolean {
  const making = () => isMakingWorktree(chatId)
  return useSyncExternalStore(onChatStarts, making, making)
}

/** The steps of the worktree the chat waits for, in whichever view. */
export function useFolderSetup(chatId: string): FolderSetup | null {
  const read = () => folderSetup(chatId)
  return useSyncExternalStore(onFolderSetups, read, read)
}
