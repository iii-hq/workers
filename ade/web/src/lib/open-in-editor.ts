import { type EditorId, type EditorTarget, editorUrl } from './editor-links'
import { requestEditorSettings } from './editor-settings-request'
import { followLink } from './follow-link'
import { loadPreferredEditor, savePreferredEditor } from './preferred-editor'
import { loadOwnEditor, reachesOtherMachines } from './own-editor'
import { filesAreElsewhere, loadSshHost } from './ssh-host'

/**
 * Open `target` in `editor`, which is preferred from then on, or in the
 * preferred one. When the engine is on another machine and nobody has said
 * how to reach it, the settings open first: a local link would name a path
 * this computer doesn't have.
 */
export function openInEditor(target: EditorTarget, editor?: EditorId): void {
  if (editor) savePreferredEditor(editor)
  const host = loadSshHost()
  const own =
    (editor ?? loadPreferredEditor()) === 'own' ? loadOwnEditor() : null
  // A link without a place for the machine would open the path here.
  const staysHere = host != null && own !== null && !reachesOtherMachines(own)
  if (staysHere || (host === undefined && filesAreElsewhere())) {
    requestEditorSettings({ target, editor })
    return
  }
  followLink(editorUrl(editor ?? loadPreferredEditor(), target, host))
}
