import {
  $getEditor,
  $getRoot,
  $getSelection,
  $isRangeSelection,
  $isTextNode,
  HISTORIC_TAG,
  type LexicalEditor,
} from 'lexical'

/** What was put into the draft at once, and the whole draft with it. */
interface PutThere {
  /** Several, when one came after the other and nothing was written between. */
  texts: Set<string>
  /** What the person had written up to the caret, which stayed there. */
  own?: string
  draft?: string
}
const putThere = new WeakMap<LexicalEditor, PutThere>()

/**
 * Call where `text` was put into the draft, a paste or a message loaded back:
 * a `/word` in it is no search, so Enter sends, until the person writes on. An
 * undo that takes it out and a redo that brings it back write nothing.
 */
export function $opensNoMenu(text: string, caretStays = false): void {
  const editor = $getEditor()
  const before = putThere.get(editor)
  // A reply that is brought back comes line by line, hundreds in one go.
  const put: PutThere = {
    texts: (before?.texts ?? new Set()).add(text),
    own: before ? before.own : caretStays ? $textToCaret() : undefined,
  }
  putThere.set(editor, put)
  let last: string | undefined
  const stop = editor.registerUpdateListener(({ editorState, tags }) => {
    if (putThere.get(editor) !== put) return stop()
    const draft = editorState.read(() => $getRoot().getTextContent())
    put.draft ??= draft
    const isWritten =
      last !== undefined && draft !== last && !tags.has(HISTORIC_TAG)
    last = draft
    if (!isWritten) return
    putThere.delete(editor)
    stop()
  })
}

function $textToCaret(): string | undefined {
  const selection = $getSelection()
  if (!$isRangeSelection(selection)) return undefined
  const { anchor } = selection
  const node = anchor.getNode()
  return $isTextNode(node)
    ? node.getTextContent().slice(0, anchor.offset)
    : undefined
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
    if (text === put.own) return match
    return [...put.texts].some((one) => one.includes(match.replaceableString))
      ? null
      : match
  }
}
