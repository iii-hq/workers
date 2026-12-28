import type { Editor } from '@tiptap/core'
import { useCallback, useSyncExternalStore } from 'react'

/** What a plugin of the editor knows, again after each change. */
export function useEditorState<T>(
  editor: Editor | null,
  read: (state: Editor['state']) => T,
  empty: T,
): T {
  const subscribe = useCallback(
    (changed: () => void) => {
      editor?.on('transaction', changed)
      return () => {
        editor?.off('transaction', changed)
      }
    },
    [editor],
  )
  return useSyncExternalStore(
    subscribe,
    () => (editor && !editor.isDestroyed ? read(editor.state) : empty),
    () => empty,
  )
}
