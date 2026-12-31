// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { AllSelection, TextSelection } from '@tiptap/pm/state'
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
  inputFrom: number,
  inputTo: number,
  text: string,
): boolean {
  const { selection, doc } = view.state
  // Dictation hands over whole words, `constructor` among them.
  const closing = Object.hasOwn(CLOSING, text) ? CLOSING[text] : undefined
  const range =
    selection instanceof AllSelection
      ? TextSelection.between(selection.$from, selection.$to)
      : selection
  if (
    view.composing ||
    !closing ||
    !(range instanceof TextSelection) ||
    range.empty ||
    // An IME replaces ranges nobody selected. After Select All a key press
    // reports the whole document, an edit in the page only its text.
    ![selection, range].some(
      ({ from, to }) => from === inputFrom && to === inputTo,
    )
  ) {
    return false
  }
  const { from, to } = range
  let special = false
  doc.nodesBetween(from, to, (node) => {
    const styled = node.marks.some(
      ({ type }) => type.name !== MARKDOWN_SOURCE_MARK,
    )
    // A line that goes on in a list item is only text on two lines.
    const chip = node.isInline && node.isAtom && node.type.name !== 'hardBreak'
    if (node.isText ? styled : chip) special = true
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
