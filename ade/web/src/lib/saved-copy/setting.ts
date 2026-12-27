import { useSyncExternalStore } from 'react'
import { forgetSavedCopy } from './store'

/**
 * Whether this browser keeps a copy of the chats to open with. On unless it
 * was turned off here; per browser, like the theme, because it is this
 * browser's disk. Turning it off deletes what is there.
 */
const KEY = 'iii-saved-copy'
const CHANGE_EVENT = 'iii:saved-copy'

// This tab keeps its choice when the browser stores nothing.
let unsaved: boolean | undefined

export function isSavedCopyOn(): boolean {
  if (unsaved !== undefined) return unsaved
  try {
    return localStorage.getItem(KEY) !== 'off'
  } catch {
    // No storage for the answer: a browser like that keeps no copy either.
    return false
  }
}

export async function setSavedCopyOn(on: boolean): Promise<void> {
  try {
    localStorage.setItem(KEY, on ? 'on' : 'off')
    unsaved = undefined
  } catch {
    unsaved = on
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
  if (!on) await forgetSavedCopy()
}

function subscribe(onChange: () => void): () => void {
  // Another tab's change arrives as a storage event; this tab's as ours.
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY || event.key === null) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useSavedCopyOn(): boolean {
  return useSyncExternalStore(subscribe, isSavedCopyOn, () => false)
}
