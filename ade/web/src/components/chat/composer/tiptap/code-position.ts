// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { Mark, type Node as ProseMirrorNode } from '@tiptap/pm/model'
import type { EditorState } from '@tiptap/pm/state'
import {
  inlineMarkdownUnitMarks,
  MARKDOWN_SOURCE_MARK,
} from '@/lib/composer-editor/rich-text'

export function isInCodeBlock(state: EditorState): boolean {
  return state.selection.$from.parent.type.spec.code === true
}

/** Pasted links and completion triggers stay literal in code, including inline code shown as its Markdown source. */
export function isInCode(state: EditorState): boolean {
  if (isInCodeBlock(state)) return true
  const {
    selection: { $from },
    schema,
    storedMarks,
  } = state
  // Just behind styled code the caret can stand outside it.
  if (schema.marks.code?.isInSet(storedMarks ?? $from.marks())) return true
  const at = $from.parentOffset
  const units = shownCodeUnits($from.parent, at, at)
  return Boolean(units[at - 1] || units[at])
}

/**
 * Like `isInCode`, but a selection counts only when all of it is text of one
 * code span. Dragging with the mouse leaves the span styled; selecting with the
 * keyboard shows its source.
 */
export function isSelectionInInlineCode(state: EditorState): boolean {
  if (isInCodeBlock(state)) return false
  const { empty, $from, $to } = state.selection
  if (empty) return isInCode(state)
  if (!$from.sameParent($to)) return false
  const { parent, parentOffset: from } = $from
  const to = $to.parentOffset
  const marks = $from.nodeAfter?.marks ?? []
  if (marks.some((mark) => mark.type.name === 'code')) {
    // Touching spans that differ in styling are separate pieces of code.
    let sameSpan = true
    parent.nodesBetween(from, to, (node) => {
      if (!Mark.sameSet(node.marks, marks)) sameSpan = false
    })
    return sameSpan
  }
  const units = shownCodeUnits(parent, from, to)
  for (let at = from; at < to; at += 1) {
    if (!units[at]) return false
  }
  return true
}

/** `isInCode` reads only the start of a selection, which at a styled span's edge is outside it. */
export function pastesIntoCode(state: EditorState): boolean {
  return isInCode(state) || isSelectionInInlineCode(state)
}

/**
 * Which characters are code in the shown source that touches `start` to `end`.
 * Shown source keeps its delimiters as text, so it has to be parsed.
 */
function shownCodeUnits(
  parent: ProseMirrorNode,
  start: number,
  end: number,
): boolean[] {
  const regions: { from: number; to: number }[] = []
  parent.forEach((child, offset) => {
    if (!child.marks.some((mark) => mark.type.name === MARKDOWN_SOURCE_MARK)) {
      return
    }
    const last = regions.at(-1)
    if (last?.to === offset) last.to += child.nodeSize
    else regions.push({ from: offset, to: offset + child.nodeSize })
  })
  const units: boolean[] = []
  for (const { from, to } of regions) {
    if (to < start || from > end) continue
    const unitMarks = inlineMarkdownUnitMarks(
      parent.textBetween(from, to, undefined, '\uFFFC'),
    )
    unitMarks.forEach((marks, index) => {
      units[from + index] = marks?.includes('code') ?? false
    })
  }
  return units
}
