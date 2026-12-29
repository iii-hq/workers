/**
 * What became of chats that were started in the background. The view that
 * started one is gone by then, so the answers are kept here.
 */
import { useSyncExternalStore } from 'react'

export const STARTED_MS = 5_000

export interface BackgroundNotice {
  /** The chat that Open shows. */
  chatId: string
  /** What the notice is called, where that isn't its chat. */
  key?: string
  title: string
  /** Why it did not start; it stays until somebody has seen it. */
  reason?: string
  /** It may have gone out after all. */
  unsure?: boolean
  /** One message to several models: how many chats, and how many started so
      far; absent `started` while their worktrees are being made. */
  several?: { of: number; started?: number }
}

let notices: readonly BackgroundNotice[] = []
const timers = new Map<string, ReturnType<typeof setTimeout>>()
const listeners = new Set<() => void>()

function show(next: readonly BackgroundNotice[]): void {
  notices = next
  for (const listener of listeners) listener()
}

export const noticeKey = ({ key, chatId }: BackgroundNotice) => key ?? chatId

export function dismissBackgroundNotice(key: string): void {
  clearTimeout(timers.get(key))
  timers.delete(key)
  if (notices.some((notice) => noticeKey(notice) === key))
    show(notices.filter((notice) => noticeKey(notice) !== key))
}

export function noticeBackgroundStart(notice: BackgroundNotice): void {
  const key = noticeKey(notice)
  dismissBackgroundNotice(key)
  show([...notices, notice])
  if (notice.reason !== undefined) return
  if (notice.several && notice.several.started === undefined) return
  timers.set(
    key,
    setTimeout(() => dismissBackgroundNotice(key), STARTED_MS),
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
