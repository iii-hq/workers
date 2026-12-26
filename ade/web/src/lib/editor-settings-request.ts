import type { EditorId, EditorTarget } from './editor-links'

/** What to open once the settings are saved. */
export interface PendingOpen {
  target: EditorTarget
  editor?: EditorId
}

type Listener = (pending: PendingOpen | undefined) => void

const listeners = new Set<Listener>()

/** Anyone may ask for the editor settings; `App` mounts the one dialog. */
export function requestEditorSettings(pending?: PendingOpen): void {
  for (const listener of [...listeners]) listener(pending)
}

export function onEditorSettingsRequest(listener: Listener): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}
