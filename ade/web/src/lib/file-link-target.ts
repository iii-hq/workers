import { useSyncExternalStore } from 'react'

/**
 * Where a click on a file in a chat opens it:
 *
 *   - `panel`  — the IDE beside the chat.
 *   - `window` — a window over the chat; the panel beside it stays as it is.
 *
 * Per browser, like the theme. The panel is the default.
 */
export type FileLinkTarget = 'panel' | 'window'

export const DEFAULT_FILE_LINK_TARGET: FileLinkTarget = 'panel'

const KEY = 'iii-file-link-target'
const CHANGE_EVENT = 'iii:file-link-target'

export function loadFileLinkTarget(): FileLinkTarget {
  try {
    const stored = localStorage.getItem(KEY)
    return stored === 'window' || stored === 'panel'
      ? stored
      : DEFAULT_FILE_LINK_TARGET
  } catch {
    return DEFAULT_FILE_LINK_TARGET
  }
}

export function saveFileLinkTarget(target: FileLinkTarget): void {
  try {
    localStorage.setItem(KEY, target)
  } catch {
    // best-effort persistence, like the other choices of this browser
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

export function useFileLinkTarget(): FileLinkTarget {
  return useSyncExternalStore(
    subscribe,
    loadFileLinkTarget,
    () => DEFAULT_FILE_LINK_TARGET,
  )
}
