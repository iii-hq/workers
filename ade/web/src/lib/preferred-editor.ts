import { useSyncExternalStore } from 'react'
import { type EditorId, isEditorId } from './editor-links'

/** The editor "Open in …" and its shortcut use: the one picked last. Per
 * browser and the same on every engine, as the editor is on this computer. */
export const DEFAULT_EDITOR: EditorId = 'vscode'

const KEY = 'iii-preferred-editor'
const CHANGE_EVENT = 'iii:preferred-editor'

export function loadPreferredEditor(): EditorId {
  try {
    const stored = localStorage.getItem(KEY)
    return isEditorId(stored) ? stored : DEFAULT_EDITOR
  } catch {
    return DEFAULT_EDITOR
  }
}

export function savePreferredEditor(editor: EditorId): void {
  try {
    localStorage.setItem(KEY, editor)
  } catch {
    // Storage is blocked or full: the pick opens, it just isn't remembered.
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  // Another tab's change arrives as a storage event; this tab's as ours.
  const onStorage = (event: StorageEvent) => {
    // No key: that tab cleared the whole storage.
    if (event.key === KEY || event.key === null) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function usePreferredEditor(): EditorId {
  return useSyncExternalStore(
    subscribe,
    loadPreferredEditor,
    () => DEFAULT_EDITOR,
  )
}
