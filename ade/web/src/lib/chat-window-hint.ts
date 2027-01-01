/**
 * Which chats were last seen in windows of their own, in localStorage: a main
 * window that starts knows before anybody can answer it, so it never shows a
 * composer for a chat that is somewhere else. Only a hint, since a window that
 * crashed never takes itself off.
 */

const KEY = 'iii-chat-windows'

export function hintedChatWindows(from: Window): string[] {
  try {
    const ids: unknown = JSON.parse(from.localStorage.getItem(KEY) ?? '[]')
    return Array.isArray(ids)
      ? ids.filter((id): id is string => typeof id === 'string')
      : []
  } catch {
    return []
  }
}

export function hintChatWindow(from: Window, id: string, open: boolean): void {
  const ids = hintedChatWindows(from)
  if (ids.includes(id) === open) return
  const next = open ? [...ids, id] : ids.filter((other) => other !== id)
  try {
    if (next.length > 0) from.localStorage.setItem(KEY, JSON.stringify(next))
    else from.localStorage.removeItem(KEY)
  } catch {
    // Storage blocked: the answer over the channel is a moment later.
  }
}
