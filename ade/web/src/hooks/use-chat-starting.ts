import { useSyncExternalStore } from 'react'
import {
  isChatStarting,
  isMakingWorktree,
  onChatStarts,
} from '@/lib/chat-start'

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
