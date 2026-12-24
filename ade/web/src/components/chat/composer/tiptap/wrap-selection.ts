// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import { TextSelection } from '@tiptap/pm/state'
import type { EditorView } from '@tiptap/pm/view'
import { surroundSelectionWithMark } from '@/lib/composer-editor/inline-marks'
import { MARKDOWN_SOURCE_MARK } from '@/lib/composer-editor/rich-text'

const CLOSING: Record<string, string> = {
  '(': ')',
  '[': ']',
  '{': '}',
  "'": "'",
  '"': '"',
  '“': '”',
  '`': '`',
  '<': '>',
  '«': '»',
  '*': '*',
  _: '_',
}

/**
 * A bracket, quote or Markdown mark typed over selected words goes around
 * them. Chips and styled words are replaced, as by any other letter.
 */
export function wrapSelection(
  view: EditorView,
  from: number,
  to: number,
  text: string,
): boolean {
  const { selection, doc } = view.state
  // Dictation hands over whole words, `constructor` among them.
  const closing = Object.hasOwn(CLOSING, text) ? CLOSING[text] : undefined
  if (
    view.composing ||
    !closing ||
    !(selection instanceof TextSelection) ||
    selection.empty ||
    // An IME replaces ranges nobody selected.
    selection.from !== from ||
    selection.to !== to
  ) {
    return false
  }
  let special = false
  doc.nodesBetween(from, to, (node) => {
    const styled = node.marks.some(
      ({ type }) => type.name !== MARKDOWN_SOURCE_MARK,
    )
    if (node.isText ? styled : node.isInline && node.isAtom) special = true
    return !special
  })
  if (special) return false
  const marked = surroundSelectionWithMark(view.state, from, to, text)
  if (marked) {
    view.dispatch(marked)
    return true
  }
  const tr = view.state.tr.insertText(closing, to).insertText(text, from)
  view.dispatch(
    tr.setSelection(
      TextSelection.create(tr.doc, from + text.length, to + text.length),
    ),
  )
  return true
}
