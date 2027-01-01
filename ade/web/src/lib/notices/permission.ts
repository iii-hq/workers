/**
 * Whether this browser lets the page show system notices. Kept current,
 * because it can be taken away in the browser's own settings at any time.
 */

import { useSyncExternalStore } from 'react'

/** `unavailable`: it has them by name, and refuses to show one. */
export type NoticePermission =
  | NotificationPermission
  | 'unsupported'
  | 'unavailable'

const REFUSED_KEY = 'iii-notices-refused'
/** Where the browser blocks storage. */
let refused = false

/** Which browser it was: after an update it is worth another try. */
function hasRefused(): boolean {
  try {
    return refused || localStorage.getItem(REFUSED_KEY) === navigator.userAgent
  } catch {
    return refused
  }
}

export function getNoticePermission(): NoticePermission {
  if (typeof Notification === 'undefined' || !window.isSecureContext)
    return 'unsupported'
  const { permission } = Notification
  return permission === 'granted' && hasRefused() ? 'unavailable' : permission
}

/** It is allowed and threw nevertheless, as on Android: it always will. */
export function noteNoticesRefused(): void {
  refused = true
  try {
    localStorage.setItem(REFUSED_KEY, navigator.userAgent)
  } catch {
    // This window remembers.
  }
  tell()
}

/** Some browsers answer only through the old callback, some throw. */
export async function requestNoticePermission(): Promise<NoticePermission> {
  if (getNoticePermission() === 'unsupported') return 'unsupported'
  try {
    await Notification.requestPermission()
  } catch {
    return 'unavailable'
  } finally {
    tell()
  }
  return getNoticePermission()
}

const listeners = new Set<() => void>()

function tell(): void {
  for (const listener of listeners) listener()
}

export function subscribeNoticePermission(listener: () => void): () => void {
  let status: PermissionStatus | undefined
  let over = false
  listeners.add(listener)
  // Not every browser says so by itself: look again when the person is back.
  window.addEventListener('focus', listener)
  const onStorage = (event: StorageEvent) => {
    if (event.key === REFUSED_KEY) listener()
  }
  window.addEventListener('storage', onStorage)
  try {
    void navigator.permissions
      ?.query({ name: 'notifications' })
      .then((found) => {
        if (over) return
        status = found
        status.addEventListener('change', listener)
      })
      .catch(() => {})
  } catch {
    // Not a name this browser can be asked about.
  }
  return () => {
    over = true
    listeners.delete(listener)
    window.removeEventListener('focus', listener)
    window.removeEventListener('storage', onStorage)
    status?.removeEventListener('change', listener)
  }
}

export function useNoticePermission(): NoticePermission {
  return useSyncExternalStore(
    subscribeNoticePermission,
    getNoticePermission,
    () => 'unsupported' as const,
  )
}

/** Tests: a browser that has never been here. */
export function resetNoticePermissionForTests(): void {
  refused = false
}
