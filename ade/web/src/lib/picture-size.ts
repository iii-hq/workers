import { useSyncExternalStore } from 'react'

/**
 * Whether a large picture is shrunk before it is sent, to what the models read
 * (`lib/attachments/downscale`). Per browser, like the send key; on by default.
 */
const KEY = 'iii-shrink-pictures'
const CHANGE_EVENT = 'iii:shrink-pictures'

export function shrinksPictures(): boolean {
  try {
    return localStorage.getItem(KEY) !== 'false'
  } catch {
    return true
  }
}

export function saveShrinksPictures(shrinks: boolean): void {
  try {
    localStorage.setItem(KEY, String(shrinks))
  } catch {
    // Nothing is kept here, so the default goes on.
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

export function useShrinksPictures(): boolean {
  return useSyncExternalStore(subscribe, shrinksPictures, () => true)
}
