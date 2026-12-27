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
/** The choice this tab could not save; it wins over storage until a save works. */
let unsaved: DictationKeyId | null = null

function storage(): Storage | null {
  try {
    return typeof window === 'undefined' ? null : window.localStorage
  } catch {
    // Storage can be blocked (private modes, policies): the default applies.
    return null
  }
}

export function readDictationKey(): DictationKeyId {
  if (unsaved !== null) return unsaved
  try {
    return parseDictationKey(storage()?.getItem(DICTATION_KEY_STORAGE))
  } catch {
    return DEFAULT_DICTATION_KEY
  }
}

export function writeDictationKey(id: DictationKeyId): void {
  const store = storage()
  try {
    if (!store) throw new Error('no storage')
    // The default is stored as nothing, so a later default change reaches it.
    if (id === DEFAULT_DICTATION_KEY) store.removeItem(DICTATION_KEY_STORAGE)
    else store.setItem(DICTATION_KEY_STORAGE, id)
    unsaved = null
  } catch {
    // Not saved (blocked or full storage): this tab keeps it until reload.
    unsaved = id
  }
  for (const listener of listeners) listener()
}

/** The last choice could not be saved: it holds for this tab only, and other tabs and a reload keep the saved one. */
export function dictationKeyUnsaved(): boolean {
  return unsaved !== null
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
