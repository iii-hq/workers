// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { Command } from '@tiptap/core'
import type { MarkType } from '@tiptap/pm/model'
import {
  AllSelection,
  type EditorState,
  NodeSelection,
  type Selection,
  TextSelection,
  type Transaction,
} from '@tiptap/pm/state'
import { type Mapping, StepMap } from '@tiptap/pm/transform'
import { caretTakesMarksBefore } from './caret'
import { markdownSourceKey } from './markdown-source'
import {
  collectStyledRanges,
  forEachUnitRun,
  NON_CODE_STYLE_MARKS,
  regionUnits,
  revealsFaithfully,
  STYLE_MARKS,
  selectionMeetsStyledText,
  sourceRegions,
  type TextRange,
  touches,
  withAdjacentDelimiters,
} from './markdown-source-regions'
import { MARKDOWN_SOURCE_MARK } from './rich-text'

function collapseRegion(
  tr: Transaction,
  region: TextRange,
  type: MarkType,
): void {
  const { schema } = tr.doc.type
  const { units } = regionUnits(tr.doc, region)
  tr.removeMark(region.from, region.to, type)
  forEachUnitRun(units, (start, end, marks) => {
    for (const name of marks ?? []) {
      const markType = schema.marks[name]
      if (markType)
        tr.addMark(region.from + start, region.from + end, markType.create())
    }
  })
  const deletions: TextRange[] = []
  forEachUnitRun(units, (start, end, marks) => {
    if (marks === null)
      deletions.push({ from: region.from + start, to: region.from + end })
  })
  for (const { from, to } of [...deletions].reverse()) tr.delete(from, to)
}

/** Parses source the selection does not touch back into marks, in place. */
function collapseMarkdownSource(
  tr: Transaction,
  keep: (region: TextRange) => boolean = () => false,
): TextRange[] {
  const type = tr.doc.type.schema.marks[MARKDOWN_SOURCE_MARK]
  if (!type) return []
  const regions: TextRange[] = []
  for (const region of sourceRegions(tr.doc, type)) {
    const extended = withAdjacentDelimiters(tr.doc, region)
    const previous = regions.at(-1)
    if (previous && extended.from <= previous.to)
      previous.to = Math.max(previous.to, extended.to)
    else regions.push(extended)
  }
  for (const region of [...regions].reverse()) {
    if (keep(region)) tr.addMark(region.from, region.to, type.create())
    else collapseRegion(tr, region, type)
  }
  return regions
}

function mapSelection(
  tr: Transaction,
  selection: Selection,
  map: (pos: number) => number,
) {
  if (selection instanceof AllSelection) return new AllSelection(tr.doc)
  if (selection instanceof NodeSelection) {
    const pos = map(selection.from)
    if (tr.doc.nodeAt(pos)) return NodeSelection.create(tr.doc, pos)
  }
  return TextSelection.create(
    tr.doc,
    map(selection.anchor),
    map(selection.head),
  )
}

/** Parses all shown source first, so a command that splits it keeps its styles. */
export const collapseShownMarkdownSource: Command = ({ tr }) => {
  const { selection } = tr
  const type = tr.doc.type.schema.marks[MARKDOWN_SOURCE_MARK]
  const marks = tr.storedMarks ?? selection.$from.marks()
  const regions = collapseMarkdownSource(tr)
  // A caret after the closing markers is outside the styles, though parsed text there is inclusive.
  if (
    type &&
    selection.empty &&
    regions.some(({ to }) => to === selection.from)
  ) {
    tr.setStoredMarks(type.removeFromSet(marks))
  }
  return true
}

export function mapRange(mapping: Mapping, { from, to }: TextRange): TextRange {
  return { from: mapping.map(from, 1), to: mapping.map(to, -1) }
}

function stripAdjacentStyledWhitespace(
  tr: Transaction,
  from: number,
  to: number,
): void {
  const { schema } = tr.doc.type
  const startOfBlock = tr.doc.resolve(from).start()
  let leadingFrom = from
  while (leadingFrom > startOfBlock) {
    const node = tr.doc.resolve(leadingFrom).nodeBefore
    if (!node?.isText) break
    const hasNonCode = NON_CODE_STYLE_MARKS.some((name) =>
      node.marks.some((mark) => mark.type.name === name),
    )
    const hasCode = node.marks.some((mark) => mark.type.name === 'code')
    if (!hasNonCode || hasCode) break
    const text = node.text!
    let ws = 0
    while (ws < text.length && /\s/.test(text[text.length - 1 - ws]!)) ws += 1
    if (ws === 0) break
    leadingFrom -= ws
    if (ws < text.length) break
  }
  if (leadingFrom < from) {
    for (const name of NON_CODE_STYLE_MARKS) {
      const markType = schema.marks[name]
      if (markType) tr.removeMark(leadingFrom, from, markType)
    }
  }
  const endOfBlock = tr.doc.resolve(to).end()
  let trailingTo = to
  while (trailingTo < endOfBlock) {
    const node = tr.doc.resolve(trailingTo).nodeAfter
    if (!node?.isText) break
    const hasNonCode = NON_CODE_STYLE_MARKS.some((name) =>
      node.marks.some((mark) => mark.type.name === name),
    )
    const hasCode = node.marks.some((mark) => mark.type.name === 'code')
    if (!hasNonCode || hasCode) break
    const text = node.text!
    let ws = 0
    while (ws < text.length && /\s/.test(text[ws]!)) ws += 1
    if (ws === 0) break
    trailingTo += ws
    if (ws < text.length) break
  }
  if (trailingTo > to) {
    for (const name of NON_CODE_STYLE_MARKS) {
      const markType = schema.marks[name]
      if (markType) tr.removeMark(to, trailingTo, markType)
    }
  }
}

/** Shows styled text the selection touches as Markdown, returning the source it added. */
function revealStyledText(
  tr: Transaction,
  type: MarkType,
  typed: boolean,
  takesBefore: boolean,
) {
  const { schema } = tr.doc.type
  const selection = tr.selection
  if (!selectionMeetsStyledText(tr.doc, selection)) return []
  const ranges = collectStyledRanges(tr.doc).filter(
    (range) => touches(selection, range) && revealsFaithfully(tr.doc, range),
  )
  const revealed: { range: TextRange; step: number }[] = []
  const insertions: { at: number; length: number; closing: boolean }[] = []
  for (const range of [...ranges].reverse()) {
    for (const name of STYLE_MARKS) {
      const markType = schema.marks[name]
      if (markType) tr.removeMark(range.from, range.to, markType)
    }
    stripAdjacentStyledWhitespace(tr, range.from, range.to)
    let length = 0
    // Inserting from the end keeps earlier positions valid; at a shared
    // position the opening marker goes in first so the closing one ends up before it.
    const markers = [...range.markers].sort(
      (left, right) =>
        right.at - left.at || Number(left.closing) - Number(right.closing),
    )
    for (const { at, closing, text } of markers) {
      tr.insert(at, schema.text(text, [type.create()]))
      insertions.push({ at, length: text.length, closing })
      length += text.length
    }
    tr.addMark(range.from, range.to + length, type.create())
    revealed.push({
      range: { from: range.from, to: range.to + length },
      step: tr.steps.length,
    })
  }
  if (ranges.length === 0) return []
  // A caret that arrives at a styled edge stays outside its markers. One that
  // just typed styled text stays inside them, so the next character continues it.
  const map = (pos: number) => {
    let next = pos
    for (const { at, length, closing } of insertions) {
      const inside =
        typed && selection.empty && (closing ? takesBefore : !takesBefore)
      if (
        at < pos ||
        (at === pos &&
          (selection instanceof NodeSelection || closing !== inside))
      ) {
        next += length
      }
    }
    return next
  }
  tr.setSelection(mapSelection(tr, selection, map))
  return revealed.map(({ range, step }) =>
    mapRange(tr.mapping.slice(step), range),
  )
}

/** Shows styled text the selection touches as Markdown, and parses source it left. */
export function normalizeMarkdownSource(
  state: EditorState,
  typed: boolean,
  hasSource: boolean,
): Transaction | null {
  const type = state.schema.marks[MARKDOWN_SOURCE_MARK]
  if (!type) return null
  const tr = state.tr
  if (hasSource)
    collapseMarkdownSource(tr, (region) => touches(state.selection, region))
  revealStyledText(tr, type, typed, caretTakesMarksBefore(state))
  return tr.docChanged ? tr : null
}

/**
 * After undo or redo, history items may point inside shown source, and a
 * rewrite in the history would clear redo. So until the next recorded edit,
 * rewrites stay out of it and only remove text they added: source the history
 * knows is hidden instead of parsed, and source revealed here is parsed back.
 */
export function normalizeDetached(
  state: EditorState,
  revealed: TextRange[],
): Transaction | null {
  const type = state.schema.marks[MARKDOWN_SOURCE_MARK]
  if (!type) return null
  const tr = state.tr
  const kept: TextRange[] = []
  for (const region of [...revealed].sort(
    (left, right) => right.from - left.from,
  )) {
    if (touches(state.selection, region)) kept.push(region)
    else collapseRegion(tr, region, type)
  }
  const added = revealStyledText(tr, type, false, caretTakesMarksBefore(state))
  if (!tr.docChanged) return null
  const shown = [
    ...kept.map((region) => mapRange(tr.mapping, region)),
    ...added,
  ]
  return tr.setMeta(markdownSourceKey, shown).setMeta('addToHistory', false)
}

/** Parses the source `normalizeDetached` revealed, leaving the document the history knows. */
export function collapseRevealed(
  state: EditorState,
  revealed: TextRange[],
): Transaction {
  const tr = state.tr
  const type = state.schema.marks[MARKDOWN_SOURCE_MARK]
  if (type) {
    for (const region of [...revealed].sort(
      (left, right) => right.from - left.from,
    )) {
      collapseRegion(tr, region, type)
    }
  }
  return tr.setMeta(markdownSourceKey, []).setMeta('addToHistory', false)
}

/** Replays `edit` after undoing `collapse`, so the history records the reveal with the edit. */
export function rebaseEdit(
  tr: Transaction,
  collapse: Transaction,
  edit: Transaction,
): Transaction {
  for (let index = collapse.steps.length - 1; index >= 0; index--) {
    tr.step(collapse.steps[index]!.invert(collapse.docs[index]!))
  }
  for (const step of edit.steps) tr.step(step)
  tr.setSelection(edit.selection.map(tr.doc, StepMap.empty)).setTime(edit.time)
  if (edit.storedMarksSet) tr.setStoredMarks(edit.storedMarks)
  if (edit.scrolledIntoView) tr.scrollIntoView()
  // Metadata has no public accessor, and grouping, paste rules and composition read it.
  type WithMeta = { meta: Record<string, unknown> }
  Object.assign(
    (tr as unknown as WithMeta).meta,
    (edit as unknown as WithMeta).meta,
  )
  return tr
}
