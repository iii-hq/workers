import { useSyncExternalStore } from 'react'

/**
 * Which composer the chat uses: `classic`, or `rich`, the TipTap one that is
 * being tried. Per browser, like the send key. A build can start people on
 * the new one with `VITE_ADE_COMPOSER=rich`; a choice made here wins.
 */
export type ComposerChoice = 'classic' | 'rich'

const KEY = 'iii-composer'
const CHANGE_EVENT = 'iii:composer'

export const DEFAULT_COMPOSER: ComposerChoice =
  import.meta.env.VITE_ADE_COMPOSER === 'rich' ? 'rich' : 'classic'

export function loadComposerChoice(): ComposerChoice {
  try {
    const stored = localStorage.getItem(KEY)
    return stored === 'classic' || stored === 'rich' ? stored : DEFAULT_COMPOSER
  } catch {
    return DEFAULT_COMPOSER
  }
}

export function saveComposerChoice(choice: ComposerChoice): void {
  try {
    localStorage.setItem(KEY, choice)
  } catch {
    // Not remembered: the next read answers the default again.
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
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

export function useComposerChoice(): ComposerChoice {
  return useSyncExternalStore(
    subscribe,
    loadComposerChoice,
    () => DEFAULT_COMPOSER,
  )
}
