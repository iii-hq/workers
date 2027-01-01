/**
 * Which chats' composers are locked. While one is, Enter adds a line and
 * nothing written there is sent. Kept apart from the draft, so sending or
 * clearing it never unlocks; only locked chats are stored, in this browser.
 */
const KEY = 'iii-send-lock'

const listeners = new Set<() => void>()
let locked = read()
/** False once the browser refused a write: then only this page knows. */
let stored = true
const latest = () => (stored ? read() : locked)

function read(): ReadonlySet<string> {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]')
    return new Set(
      Array.isArray(ids)
        ? ids.filter((id): id is string => typeof id === 'string')
        : [],
    )
  } catch {
    return new Set()
  }
}

function show(next: ReadonlySet<string>): void {
  locked = next
  for (const listener of listeners) listener()
}

export function isSendLocked(chatId: string): boolean {
  return locked.has(chatId)
}

export function toggleSendLock(chatId: string): void {
  // From storage: another tab may have locked its own chats since.
  const next = new Set(latest())
  if (locked.has(chatId)) next.delete(chatId)
  else next.add(chatId)
  try {
    localStorage.setItem(KEY, JSON.stringify([...next]))
    stored = true
  } catch {
    stored = false
    // It holds in this tab, only not past a reload.
  }
  show(next)
}

function onStorage(event: StorageEvent): void {
  if (event.key === KEY || event.key === null) show(latest())
}

export function subscribeSendLocks(listener: () => void): () => void {
  if (listeners.size === 0) {
    show(latest())
    window.addEventListener('storage', onStorage)
  }
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
    if (listeners.size === 0) window.removeEventListener('storage', onStorage)
  }
}
