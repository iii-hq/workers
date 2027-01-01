/**
 * What became of chats that were started in the background. The view that
 * started one is gone by then, so the answers are kept here.
 */
import { useSyncExternalStore } from 'react'

export const STARTED_MS = 5_000

export interface BackgroundNotice {
  chatId: string
  title: string
  /** Why it did not start; it stays until somebody has seen it. */
  reason?: string
  /** It may have gone out after all. */
  unsure?: boolean
  /** It still starts, and goes on once somebody decides something in it. */
  waits?: boolean
  /** What asks the person something in the chat; it stays until the answer. */
  asks?: string
  /** The message waits for that answer. */
  holds?: boolean
}

let notices: readonly BackgroundNotice[] = []
const timers = new Map<string, ReturnType<typeof setTimeout>>()
const listeners = new Set<() => void>()

function show(next: readonly BackgroundNotice[]): void {
  notices = next
  for (const listener of listeners) listener()
}

export function dismissBackgroundNotice(chatId: string): void {
  clearTimeout(timers.get(chatId))
  timers.delete(chatId)
  if (notices.some((notice) => notice.chatId === chatId))
    show(notices.filter((notice) => notice.chatId !== chatId))
}

export function noticeBackgroundStart(notice: BackgroundNotice): void {
  // That it started says less than that something waits there.
  const before = notices.find(({ chatId }) => chatId === notice.chatId)
  if (before?.asks && notice.asks === undefined && notice.reason === undefined)
    return
  dismissBackgroundNotice(notice.chatId)
  show([...notices, notice])
  if (notice.reason !== undefined || notice.asks !== undefined) return
  timers.set(
    notice.chatId,
    setTimeout(() => dismissBackgroundNotice(notice.chatId), STARTED_MS),
  )
}

/** A reload stopped its first message, which is its draft now. */
export function noticeInterrupted(
  chatId: string,
  title: string,
  unsure = false,
): void {
  noticeBackgroundStart(
    unsure
      ? {
          chatId,
          title,
          unsure,
          reason:
            'the page was reloaded while it went out. Look before you send it again',
        }
      : { chatId, title, reason: 'the page was reloaded' },
  )
}

export function backgroundNotices(): readonly BackgroundNotice[] {
  return notices
}

export function useBackgroundNotices(): readonly BackgroundNotice[] {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    backgroundNotices,
    backgroundNotices,
  )
}
