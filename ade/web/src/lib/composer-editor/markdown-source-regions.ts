// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { MarkType, Node as ProseMirrorNode } from '@tiptap/pm/model'
import type { Selection } from '@tiptap/pm/state'
import { inlineMarkdownUnitMarks, type RichTextMark } from './rich-text'
import { serializeEditorDoc } from './to-markdown'

export const STYLE_MARKS: RichTextMark[] = ['bold', 'italic', 'strike', 'code']

export const NON_CODE_STYLE_MARKS: Exclude<RichTextMark, 'code'>[] = [
  'bold',
  'italic',
  'strike',
]

export const PREVIEW_TAGS: Record<Exclude<RichTextMark, 'code'>, string> = {
  bold: 'strong',
  italic: 'em',
  strike: 's',
}

const ATOM_TEXT = '￼'

const DELIMITER = /[*_~`]/

export type TextRange = { from: number; to: number }

type StyledRange = TextRange & {
  escapedOpener: boolean
  markers: { at: number; closing: boolean; text: string }[]
}

/** Whether a styled node overlaps or borders the selection, without serializing the document. */
export function selectionMeetsStyledText(
  doc: ProseMirrorNode,
  { from, to }: Selection,
): boolean {
  let found = false
  doc.nodesBetween(
    Math.max(0, from - 1),
    Math.min(doc.content.size, to + 1),
    (node) => {
      found ||= STYLE_MARKS.some((name) =>
        node.marks.some((mark) => mark.type.name === name),
      )
      return !found
    },
  )
  return found
}

export function collectStyledRanges(doc: ProseMirrorNode): StyledRange[] {
  const ranges: StyledRange[] = []
  const map = serializeEditorDoc(doc)
  let range: StyledRange | null = null
  let openLength = 0
  for (const run of map.runs) {
    if (run.nodeName === 'codeBlock') continue
    if (run.openLen > 0) {
      let backslashes = 0
      while (map.value[run.mdStart - backslashes - 1] === '\\') backslashes += 1
      range ??= {
        from: run.pmPos,
        to: run.pmPos,
        escapedOpener: backslashes % 2 !== 0,
        markers: [],
      }
      range.markers.push({
        at: run.pmPos,
        closing: false,
        text: map.value.slice(run.mdStart, run.mdStart + run.openLen),
      })
    }
    if (range === null) continue
    range.to = run.pmPos + run.docLen
    if (run.closeLen > 0) {
      const end = run.mdStart + run.mdLen
      range.markers.push({
        at: range.to,
        closing: true,
        text: map.value.slice(end - run.closeLen, end),
      })
    }
    openLength += run.openLen - run.closeLen
    if (openLength === 0) {
      ranges.push(range)
      range = null
    }
  }
  return ranges
}

/** Whether the Markdown that reveal shows for `range` parses back to the same styles. */
export function revealsFaithfully(
  doc: ProseMirrorNode,
  range: StyledRange,
): boolean {
  if (range.escapedOpener) return false
  const adjacent = withAdjacentDelimiters(doc, range)
  if (adjacent.from !== range.from || adjacent.to !== range.to) return false
  // Parsing keeps escapes as text, so styled `path\` or `2*3` stays styled, unshown.
  const markers = [...range.markers].sort(
    (left, right) =>
      left.at - right.at || Number(right.closing) - Number(left.closing),
  )
  const expected: Array<RichTextMark[] | null> = []
  let text = ''
  let next = 0
  const addMarkers = (pos: number) => {
    for (; next < markers.length && markers[next]!.at <= pos; next++) {
      text += markers[next]!.text
      expected.push(...markers[next]!.text.split('').map(() => null))
    }
  }
  doc.nodesBetween(range.from, range.to, (node, pos) => {
    if (!node.isInline) return true
    const marks = STYLE_MARKS.filter((name) =>
      node.marks.some((mark) => mark.type.name === name),
    )
    const from = Math.max(pos, range.from)
    const content = node.isText
      ? node.text!.slice(from - pos, range.to - pos)
      : ATOM_TEXT
    for (let index = 0; index < content.length; index++) {
      addMarkers(from + index)
      text += content[index]
      expected.push(marks)
    }
    return false
  })
  addMarkers(range.to)
  return inlineMarkdownUnitMarks(text).every((marks, index) =>
    sameMarks(marks, expected[index]!),
  )
}

export function touches(
  selection: Selection,
  { from, to }: TextRange,
): boolean {
  return selection.empty
    ? selection.from >= from && selection.from <= to
    : selection.from < to && selection.to > from
}

export function sourceRegions(
  doc: ProseMirrorNode,
  type: MarkType,
): TextRange[] {
  const regions: TextRange[] = []
  doc.descendants((node, pos) => {
    if (!node.isTextblock) return true
    let current: TextRange | null = null
    node.forEach((child, offset) => {
      const start = pos + 1 + offset
      if (!type.isInSet(child.marks)) {
        current = null
      } else if (current) {
        current.to = start + child.nodeSize
      } else {
        current = { from: start, to: start + child.nodeSize }
        regions.push(current)
      }
    })
    return false
  })
  return regions
}

/** Takes in delimiters typed beside the source, like a closing `**` retyped after its text. */
export function withAdjacentDelimiters(
  doc: ProseMirrorNode,
  region: TextRange,
): TextRange {
  const before = doc.resolve(region.from).nodeBefore
  const after = doc.resolve(region.to).nodeAfter
  let from = region.from
  let to = region.to
  if (before?.isText && before.marks.length === 0) {
    const text = before.text!
    let count = 0
    while (
      count < text.length &&
      DELIMITER.test(text[text.length - 1 - count]!)
    )
      count += 1
    // Only an odd backslash run escapes the first adjacent delimiter.
    let backslashes = 0
    while (text[text.length - 1 - count - backslashes] === '\\')
      backslashes += 1
    if (count > 0 && backslashes % 2 === 1) count -= 1
    from -= count
  }
  if (after?.isText && after.marks.length === 0) {
    const text = after.text!
    let count = 0
    while (count < text.length && DELIMITER.test(text[count]!)) count += 1
    to += count
  }
  return { from, to }
}

function sameMarks(
  left: RichTextMark[] | null,
  right: RichTextMark[] | null,
): boolean {
  if (left === null || right === null) return left === right
  return (
    left.length === right.length && left.every((mark) => right.includes(mark))
  )
}

/** Calls `visit` for each run of units that parse the same way. */
export function forEachUnitRun(
  units: ReadonlyArray<RichTextMark[] | null>,
  visit: (start: number, end: number, marks: RichTextMark[] | null) => void,
): void {
  let start = 0
  while (start < units.length) {
    let end = start + 1
    while (end < units.length && sameMarks(units[end]!, units[start]!)) end += 1
    visit(start, end, units[start]!)
    start = end
  }
}

export function regionUnits(doc: ProseMirrorNode, { from, to }: TextRange) {
  const text = doc.textBetween(from, to, undefined, ATOM_TEXT)
  return { text, units: inlineMarkdownUnitMarks(text) }
}
