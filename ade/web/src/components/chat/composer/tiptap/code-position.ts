// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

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
  } = state
  if (schema.marks.code?.isInSet($from.marks())) return true
  const sourceType = schema.marks[MARKDOWN_SOURCE_MARK]
  if (!sourceType) return false
  const regions: { from: number; to: number }[] = []
  $from.parent.forEach((child, offset) => {
    if (!sourceType.isInSet(child.marks)) return
    const last = regions.at(-1)
    if (last?.to === offset) last.to += child.nodeSize
    else regions.push({ from: offset, to: offset + child.nodeSize })
  })
  const caret = $from.parentOffset
  const region = regions.find(({ from, to }) => from <= caret && caret <= to)
  if (!region) return false
  // Shown source keeps its delimiters as text, so parse it to see whether the caret sits in a code span.
  const units = inlineMarkdownUnitMarks(
    $from.parent.textBetween(region.from, region.to, undefined, '￼'),
  )
  const at = caret - region.from
  return Boolean(units[at - 1]?.includes('code') || units[at]?.includes('code'))
}
