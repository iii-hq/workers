import {
  $getEditor,
  $getRoot,
  $getSelection,
  $isRangeSelection,
  $isTextNode,
  type LexicalEditor,
} from 'lexical'

/**
 * What was put into the draft at once: its text up to the caret, and the whole
 * draft with it, once Lexical has joined it to the words around it and made
 * its pills.
 */
const putThere = new WeakMap<LexicalEditor, { text: string; draft?: string }>()

/**
 * Call where text was put into the draft, a paste or a message loaded back,
 * with the caret behind it: a `/word` at its end is no search, so Enter sends.
 */
export function $opensNoMenu(): void {
  const selection = $getSelection()
  if (!$isRangeSelection(selection)) return
  const { offset } = selection.anchor
  const node = selection.anchor.getNode()
  if ($isTextNode(node))
    putThere.set($getEditor(), { text: node.getTextContent().slice(0, offset) })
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
    if (!put) return match
    const draft = $getRoot().getTextContent()
    put.draft ??= draft
    if (put.draft !== draft) {
      putThere.delete(editor)
      return match
    }
    return match && put.text.endsWith(match.replaceableString) ? null : match
  }
}
