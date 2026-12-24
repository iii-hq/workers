// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import { Mark } from '@tiptap/pm/model'
import type { EditorState, Transaction } from '@tiptap/pm/state'
import { MARKDOWN_SOURCE_MARK } from './rich-text'

// Shown Markdown source has real characters at its edges, so it needs no extra stop.
// Styled boundaries need two caret stops at one position, one for each side's marks.
function styleMarks(marks: readonly Mark[]): readonly Mark[] {
  return marks.filter((mark) => mark.type.name !== MARKDOWN_SOURCE_MARK)
}

function styledEdge(state: EditorState) {
  const { selection } = state
  if (!selection.empty) return null
  const { $from } = selection
  if (!$from.parent.inlineContent) return null
  const before = styleMarks($from.nodeBefore?.marks ?? Mark.none)
  const after = styleMarks($from.nodeAfter?.marks ?? Mark.none)
  if (Mark.sameSet(before, after)) return null
  return {
    before,
    after,
    current: styleMarks(state.storedMarks ?? $from.marks()),
  }
}

export function caretTakesMarksBefore(state: EditorState): boolean {
  const edge = styledEdge(state)
  return edge !== null && Mark.sameSet(edge.current, edge.before)
}

export function stepCaretAcrossStyledEdge(
  state: EditorState,
  direction: -1 | 1,
): Transaction | null {
  const edge = styledEdge(state)
  if (!edge) return null
  if (
    !Mark.sameSet(edge.current, edge.before) &&
    !Mark.sameSet(edge.current, edge.after)
  ) {
    return null
  }
  const target = direction === -1 ? edge.before : edge.after
  if (Mark.sameSet(edge.current, target)) return null
  return state.tr.setStoredMarks(target)
}
