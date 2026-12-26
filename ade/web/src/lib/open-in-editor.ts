import { type EditorId, type EditorTarget, editorUrl } from './editor-links'
import { followLink } from './follow-link'
import { loadPreferredEditor, savePreferredEditor } from './preferred-editor'

/** Open `target` in `editor`, which is preferred from then on, or in the
 * preferred one. */
export function openInEditor(target: EditorTarget, editor?: EditorId): void {
  if (editor) savePreferredEditor(editor)
  followLink(editorUrl(editor ?? loadPreferredEditor(), target))
}
