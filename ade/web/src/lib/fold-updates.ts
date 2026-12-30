import { useSyncExternalStore } from 'react'

/**
 * Whether a short reply to a background event folds once a newer one
 * replaced it (`components/chat/update-folds.ts`). Off until someone turns it
 * on. Per browser, like the send key.
 */
const KEY = 'iii-fold-updates'
const CHANGE_EVENT = 'iii:fold-updates'

export function loadFoldUpdates(): boolean {
  try {
    return localStorage.getItem(KEY) === 'true'
  } catch {
    return false
  }
}

export function saveFoldUpdates(enabled: boolean): void {
  try {
    localStorage.setItem(KEY, String(enabled))
  } catch {
    // best-effort browser preference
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

export function useFoldUpdates(): boolean {
  return useSyncExternalStore(subscribe, loadFoldUpdates, () => false)
}
