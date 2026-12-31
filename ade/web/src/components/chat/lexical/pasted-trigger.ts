import { $getEditor, $getRoot, HISTORIC_TAG, type LexicalEditor } from 'lexical'

/** What was put into the draft at once, and the whole draft with it. */
interface PutThere {
  text: string
  draft?: string
}
const putThere = new WeakMap<LexicalEditor, PutThere>()

/**
 * Call where `text` was put into the draft, a paste or a message loaded back:
 * a `/word` in it is no search, so Enter sends, until the person writes on. An
 * undo that takes it out and a redo that brings it back write nothing.
 */
export function $opensNoMenu(text: string): void {
  const editor = $getEditor()
  const put: PutThere = { text }
  putThere.set(editor, put)
  let last: string | undefined
  const stop = editor.registerUpdateListener(({ editorState, tags }) => {
    const draft = editorState.read(() => $getRoot().getTextContent())
    put.draft ??= draft
    const isWritten =
      last !== undefined && draft !== last && !tags.has(HISTORIC_TAG)
    last = draft
    if (isWritten && putThere.get(editor) === put) putThere.delete(editor)
    if (putThere.get(editor) !== put) stop()
  })
}

/**
 * A menu's trigger that leaves out what was put there until the person writes
 * on. A search they began goes on when its rest is pasted.
 */
export function afterTyping<Match extends { replaceableString: string }>(
  trigger: (text: string, editor: LexicalEditor) => Match | null,
): (text: string, editor: LexicalEditor) => Match | null {
  return (text, editor) => {
    const match = trigger(text, editor)
    const put = putThere.get(editor)
    if (!match || !put) return match
    const draft = $getRoot().getTextContent()
    if (draft !== (put.draft ?? draft)) return match
    return put.text.includes(match.replaceableString) ? null : match
  }
}
