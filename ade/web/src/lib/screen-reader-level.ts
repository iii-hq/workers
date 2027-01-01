import { useSyncExternalStore } from 'react'

/**
 * How much of an open chat a screen reader hears:
 *
 *   - `status`     — a turn starting, needing the person, and ending.
 *   - `messages`   — also what the agent writes before its last message.
 *   - `everything` — also each step the agent is on.
 *
 * Per browser, like the theme. What the chat shows or hides on screen has no
 * say in it.
 */
export type ScreenReaderLevel = 'status' | 'messages' | 'everything'

export const DEFAULT_SCREEN_READER_LEVEL: ScreenReaderLevel = 'status'

const KEY = 'iii-screen-reader-level'
const CHANGE_EVENT = 'iii:screen-reader-level'

function isScreenReaderLevel(value: unknown): value is ScreenReaderLevel {
  return value === 'status' || value === 'messages' || value === 'everything'
}

/** The choice while storage is blocked: it lasts as long as the page. */
let unsaved: ScreenReaderLevel | null = null

export function loadScreenReaderLevel(): ScreenReaderLevel {
  if (unsaved) return unsaved
  try {
    const stored = localStorage.getItem(KEY)
    return isScreenReaderLevel(stored) ? stored : DEFAULT_SCREEN_READER_LEVEL
  } catch {
    return DEFAULT_SCREEN_READER_LEVEL
  }
}

export function saveScreenReaderLevel(level: ScreenReaderLevel): void {
  try {
    localStorage.setItem(KEY, level)
    unsaved = null
  } catch {
    unsaved = level
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  // Another tab's change arrives as a storage event; this tab's as ours.
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useScreenReaderLevel(): ScreenReaderLevel {
  return useSyncExternalStore(
    subscribe,
    loadScreenReaderLevel,
    () => DEFAULT_SCREEN_READER_LEVEL,
  )
}
