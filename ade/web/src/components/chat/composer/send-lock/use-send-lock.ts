import { useMemo, useSyncExternalStore } from 'react'
import {
  isSendLocked,
  subscribeSendLocks,
  toggleSendLock,
} from './send-lock-store'

export interface SendLock {
  /** Closed by hand: nothing written here is sent, and Enter adds a line. */
  on: boolean
  toggle: () => void
}

/**
 * The lock of the chat's own composer; undefined for one without a chat.
 * Answers to the agent and a worker page's own "send" do not ask it: each is
 * a message of its own, not what is written here.
 */
export function useSendLock(chatId: string | undefined): SendLock | undefined {
  const read = () => chatId !== undefined && isSendLocked(chatId)
  const on = useSyncExternalStore(subscribeSendLocks, read, () => false)
  return useMemo(
    () =>
      chatId === undefined
        ? undefined
        : { on, toggle: () => toggleSendLock(chatId) },
    [chatId, on],
  )
}
