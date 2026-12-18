/**
 * Which key dictates, as the person chose it on the Voice page. It is kept
 * in this browser, not in the worker's configuration: the key belongs to
 * the keyboard in front of the person, and the Mac and the Windows laptop
 * that reach the same worker each want their own. Every tab of the console
 * follows a change at once (`storage` events), and the gesture reads the
 * current value on each key press.
 */

import { useCallback, useSyncExternalStore } from 'react'
import { type DictationKeyId, DEFAULT_DICTATION_KEY, parseDictationKey } from './dictation-key'

export const DICTATION_KEY_STORAGE = 'iii-voice-dictation-key'

const listeners = new Set<() => void>()

function storage(): Storage | null {
  try {
    return typeof window === 'undefined' ? null : window.localStorage
  } catch {
    // Storage can be blocked (private modes, policies): the default applies.
    return null
  }
}

export function readDictationKey(): DictationKeyId {
  try {
    return parseDictationKey(storage()?.getItem(DICTATION_KEY_STORAGE))
  } catch {
    return DEFAULT_DICTATION_KEY
  }
}

export function writeDictationKey(id: DictationKeyId): void {
  try {
    // The default is stored as nothing, so a later default change reaches it.
    if (id === DEFAULT_DICTATION_KEY) storage()?.removeItem(DICTATION_KEY_STORAGE)
    else storage()?.setItem(DICTATION_KEY_STORAGE, id)
  } catch {
    // Not saved; this tab still uses it until reload.
  }
  for (const listener of listeners) listener()
}

export function subscribeDictationKey(listener: () => void): () => void {
  listeners.add(listener)
  const onStorage = (event: StorageEvent) => {
    if (event.key === null || event.key === DICTATION_KEY_STORAGE) listener()
  }
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

/** The chosen key, and a setter; components re-render when it changes anywhere. */
export function useDictationKey(): [DictationKeyId, (id: DictationKeyId) => void] {
  const id = useSyncExternalStore(subscribeDictationKey, readDictationKey, () => DEFAULT_DICTATION_KEY)
  return [id, useCallback((next: DictationKeyId) => writeDictationKey(next), [])]
}
