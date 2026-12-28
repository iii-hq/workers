import type { Editor } from '@tiptap/core'
import { isInCode } from './code-position'
import type { DraftEditorHandle } from './DraftEditor'
import { insertDraftText } from './paste'

/** Writes a secret's reference behind the draft, never into a code block or a list. */
export function appendReference(draft: DraftEditorHandle | null, text: string) {
  const last = draft?.editor()?.state.doc.lastChild
  draft?.append(text, !last || last.type.name === 'paragraph')
  draft?.focus()
}

/** Writes it where the caret was, set off by spaces; in code it goes behind. */
export function insertReference(draft: DraftEditorHandle | null, text: string) {
  const editor: Editor | null | undefined = draft?.editor()
  if (!editor) return
  const { state } = editor
  if (!state.selection.empty || isInCode(state)) {
    return appendReference(draft, text)
  }
  const { nodeBefore, nodeAfter } = state.selection.$from
  const gap = nodeBefore && !/\s$/.test(nodeBefore.text ?? '') ? ' ' : ''
  const after = /^\s/.test(nodeAfter?.text ?? '') ? '' : ' '
  insertDraftText(editor, `${gap}${text}${after}`, { sameLine: true })
  draft?.focus()
}
