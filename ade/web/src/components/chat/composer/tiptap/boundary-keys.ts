// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import { TextSelection } from '@tiptap/pm/state'
import type { EditorView } from '@tiptap/pm/view'
import { caretLineDirection } from '@/lib/composer-editor/line-direction'
import { shortcutPlatform } from '@/lib/keybindings/bindings'

/** Where a Mac's ⌘ with an arrow, Home or End goes. */
function boundaryOf(event: KeyboardEvent) {
  if (event.altKey || event.ctrlKey) return null
  const { key } = event
  if (!event.metaKey) {
    return key === 'Home' || key === 'End' ? 'lineboundary' : null
  }
  if (key === 'ArrowLeft' || key === 'ArrowRight') return 'lineboundary'
  return key === 'ArrowUp' || key === 'ArrowDown' ? 'documentboundary' : null
}

/**
 * Those keys on a Mac. The browser finds the visual line, but Chromium does
 * not move on from just before a chip that starts one, so this steps over it.
 */
export function moveToBoundary(
  view: EditorView,
  event: KeyboardEvent,
): boolean {
  const boundary = shortcutPlatform() === 'mac' ? boundaryOf(event) : null
  const selection = view.dom.ownerDocument.getSelection()
  if (
    !boundary ||
    !selection?.anchorNode ||
    !view.dom.contains(selection.anchorNode) ||
    typeof selection.modify !== 'function'
  ) {
    return false
  }
  const start =
    caretLineDirection(view.state) === 'rtl' ? 'ArrowRight' : 'ArrowLeft'
  const back = ['Home', 'ArrowUp', start].includes(event.key)
  for (;;) {
    const { focusNode, focusOffset } = selection
    selection.modify(
      event.shiftKey ? 'extend' : 'move',
      back ? 'backward' : 'forward',
      boundary,
    )
    const stuck =
      selection.focusNode === focusNode && selection.focusOffset === focusOffset
    const chip = focusNode?.childNodes[focusOffset]
    if (
      back ||
      !stuck ||
      !focusNode ||
      !(chip instanceof HTMLElement) ||
      chip.isContentEditable
    ) {
      break
    }
    if (event.shiftKey) selection.extend(focusNode, focusOffset + 1)
    else selection.collapse(focusNode, focusOffset + 1)
  }
  const { anchorNode, anchorOffset, focusNode, focusOffset } = selection
  if (!anchorNode || !focusNode) return true
  const tr = view.state.tr
  tr.setSelection(
    TextSelection.create(
      tr.doc,
      view.posAtDOM(anchorNode, anchorOffset),
      view.posAtDOM(focusNode, focusOffset),
    ),
  )
  // Beside a styled word the caret has two stops; this is the outer one.
  if (tr.selection.empty) {
    const { nodeBefore, nodeAfter } = tr.selection.$head
    tr.setStoredMarks((back ? nodeBefore : nodeAfter)?.marks ?? [])
  }
  view.dispatch(tr.scrollIntoView())
  return true
}
