/**
 * New chats that a tab of this browser is sending right now. The browser keeps
 * the words of an unsent chat for all its tabs, and a start can take minutes:
 * without this another tab would offer the same message, to be sent twice.
 */
const KEY = 'iii-unsent-going:'
/** A tab in the background may write once a minute only. */
export const GOING_MS = 75_000
const RENEW_MS = 15_000

/** Those this tab sends. */
const mine = new Map<string, ReturnType<typeof setInterval>>()

export function tellGoing(id: string): void {
  if (mine.has(id)) return
  const tell = () => {
    try {
      localStorage.setItem(KEY + id, String(Date.now()))
    } catch {
      // Then the other tabs show it as one that is not sent.
    }
  }
  tell()
  mine.set(id, setInterval(tell, RENEW_MS))
}

/** It is sent, or it did not go out. */
export function tellGoingEnded(id: string): void {
  clearInterval(mine.get(id))
  mine.delete(id)
  try {
    localStorage.removeItem(KEY + id)
  } catch {
    // Nothing was told then.
  }
}

// Closed in the middle, the words are any tab's again.
if (typeof window !== 'undefined')
  window.addEventListener('pagehide', () => {
    for (const id of [...mine.keys()]) tellGoingEnded(id)
  })

/** Another tab sends this chat's first message right now. */
export function isGoingElsewhere(id: string): boolean {
  if (mine.has(id)) return false
  try {
    return Number(localStorage.getItem(KEY + id)) > Date.now() - GOING_MS
  } catch {
    return false
  }
}

/** The chat a change in the browser's store is about, if it is about this. */
export const goingChatOf = (key: string | null): string | null =>
  key?.startsWith(KEY) ? key.slice(KEY.length) : null
