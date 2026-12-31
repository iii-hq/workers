// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { continuesListItem, parseOpeningFence } from './line-syntax'
import { splitComposerTokens } from './tokens'

export interface ComposerListEdit {
  start: number
  end: number
  replacement: string
  /** Expanded caret offset after the edit is applied. */
  cursorAfter: number
}

export type ListMarker =
  | {
      kind: 'ordered'
      indent: string
      numberText: string
      delimiter: '.' | ')'
      space: string
      task: boolean
    }
  | { kind: 'task'; indent: string; bullet: string; space: string }
  | { kind: 'bullet'; indent: string; bullet: string; space: string }

interface ParsedListMarker {
  marker: ListMarker
  markerEnd: number
  /** Column a nested item must reach to belong to this item. */
  contentColumn: number
}

const TASK_CHECKBOX = /^\[[ xX]\]((?:[ \t]+)|\s*$)/

export function parseListMarker(line: string): ParsedListMarker | null {
  const indent = line.match(/^[ \t]*/)?.[0] ?? ''
  const rest = line.slice(indent.length)
  const ordered = rest.match(/^(\d{1,9})([.)])((?:[ \t]+)|\s*$)/)
  if (ordered && ordered[1] !== undefined && ordered[2] !== undefined) {
    const space = ordered[3] ?? ''
    const checkbox =
      space === '' ? null : rest.slice(ordered[0].length).match(TASK_CHECKBOX)
    return {
      marker: {
        kind: 'ordered',
        indent,
        numberText: ordered[1],
        delimiter: ordered[2] === ')' ? ')' : '.',
        space: checkbox ? (checkbox[1] ?? '') : space,
        task: checkbox !== null,
      },
      markerEnd:
        indent.length + ordered[0].length + (checkbox?.[0].length ?? 0),
      contentColumn: contentColumn(indent, ordered[1].length + 1, space),
    }
  }
  // The checkbox is item content, so a task's content starts after its bullet.
  const task = rest.match(/^([-*+])([ \t]{1,4})\[[ xX]\]((?:[ \t]+)|\s*$)/)
  if (
    task &&
    task[1] !== undefined &&
    task[2] !== undefined &&
    indentWidth(task[2], indentWidth(indent) + 1) <= 4
  ) {
    return {
      marker: { kind: 'task', indent, bullet: task[1], space: task[3] ?? '' },
      markerEnd: indent.length + task[0].length,
      contentColumn: contentColumn(indent, 1, task[2]),
    }
  }
  const bullet = rest.match(/^([-*+])((?:[ \t]+)|\s*$)/)
  if (bullet && bullet[1] !== undefined) {
    const space = bullet[2] ?? ''
    return {
      marker: { kind: 'bullet', indent, bullet: bullet[1], space },
      markerEnd: indent.length + bullet[0].length,
      contentColumn: contentColumn(indent, 1, space),
    }
  }
  return null
}

// CommonMark content follows 1-4 columns of padding; wider padding is code, so the content
// column sits one column past the marker.
export function contentColumn(
  indent: string,
  markerWidth: number,
  padding: string,
): number {
  const markerEnd = indentWidth(indent) + markerWidth
  const space = indentWidth(padding, markerEnd)
  return markerEnd + (space >= 1 && space <= 4 ? space : 1)
}

// CommonMark ordered markers allow at most nine digits.
const MAX_ORDERED_MARKER = 999_999_999

export function nextOrderedMarkerText(marker: string): string {
  const numberText = marker.slice(0, -1)
  const delimiter = marker.slice(-1)
  const next = String(Number.parseInt(numberText, 10) + 1).padStart(
    numberText.length,
    '0',
  )
  return `${next.length <= 9 ? next : numberText}${delimiter}`
}

// Markdown tabs advance to the next four-column stop.
export function indentWidth(line: string, fromColumn = 0): number {
  let column = fromColumn
  for (const char of line) {
    if (char === ' ') column += 1
    else if (char === '\t') column += 4 - (column % 4)
    else break
  }
  return column - fromColumn
}

export function renumberFollowingItems(
  value: string,
  afterLineEnd: number,
  marker: Extract<ListMarker, { kind: 'ordered' }>,
  tokens: ReturnType<typeof inlineTokenRanges>,
  startExpected = Number.parseInt(marker.numberText, 10) + 2,
  // Set when these items are left under an item Shift+Tab lifted: its new content column, how
  // far that column moved, where the selection being lifted ends, and whether the lifted item
  // went on numbering its parent's list.
  lifted = { contentColumn: 0, shift: 0, selectedEnd: 0, continues: true },
  // Set by Tab to the indented item's original indent width: its selected sub-items move
  // deeper with it instead of staying behind, so they are skipped rather than ending the list.
  movedFromWidth: number | null = null,
): { end: number; text: string } | null {
  const baseWidth = indentWidth(marker.indent)
  let padding: string | undefined
  const parts: string[] = []
  // Track the original content columns: a tab after a marker can absorb a width change.
  const parents: Array<{
    column: number
    shift: number
    from: string
    indent: string
  }> = []
  // The moved items the next line could nest under, by the indent each had and now has.
  const open: Array<{ from: string; to: string }> = []
  let expected = startExpected
  let position = afterLineEnd
  let copiedUntil = afterLineEnd
  let tokenIndex = 0
  while (position < value.length && expected <= MAX_ORDERED_MARKER) {
    const lineStart = position + 1
    const nextBreak = value.indexOf('\n', lineStart)
    const lineEnd = nextBreak === -1 ? value.length : nextBreak
    position = lineEnd
    let token = tokens[tokenIndex]
    while (token && token.end <= lineStart) {
      tokenIndex += 1
      token = tokens[tokenIndex]
    }
    // A newline inside a chip does not start a list item.
    if (token && token.start < lineStart) continue

    const line = value.slice(lineStart, lineEnd)
    const width = indentWidth(line)
    const selected = lineStart < lifted.selectedEnd
    // The lines of a code block are none of the list's.
    if (line.trim() === '' || parseOpeningFence(line)) break
    if (movedFromWidth !== null && selected && width > movedFromWidth) continue
    if (
      width < baseWidth ||
      (movedFromWidth !== null && !line.startsWith(marker.indent))
    )
      break
    while (parents.length && parents[parents.length - 1]!.column > width)
      parents.pop()
    if (width > baseWidth) {
      // A child the lifted item keeps short of its content column would take the padded
      // siblings as its own children. A selected child still moves with the lifted item.
      const shift = selected ? lifted.shift : 0
      if (width + shift < lifted.contentColumn) padding ??= ''
      if (!parents.length) continue
      const indent = line.match(/^[ \t]*/)?.[0] ?? ''
      const parentIndex = parents
        .map((parent) => indent.startsWith(parent.from))
        .lastIndexOf(true)
      const parent = parents[parentIndex]
      // The editor nests a line under the item whose indent it starts with, so a child takes
      // its parent's new indent as a prefix, and a line that was not nested that way stays put.
      if (parent) parents.length = parentIndex + 1
      let moved = parent
        ? parent.indent +
          ' '.repeat(width + parent.shift - indentWidth(parent.indent))
        : indent
      // An item whose tab kept it beside a narrower one would now start with that item's
      // spaces and nest under it, so it takes the same indent instead.
      for (let top = open.at(-1); top; top = open.at(-1)) {
        if (indent !== top.from && indent.startsWith(top.from)) break
        if (moved.startsWith(top.to)) moved = top.to
        open.pop()
      }
      parts.push(value.slice(copiedUntil, lineStart), moved)
      copiedUntil = lineStart + indent.length
      const child = parseListMarker(line)
      if (child) open.push({ from: indent, to: moved })
      if (child && parent) {
        const after = parseListMarker(moved + line.slice(indent.length))!
        parents.push({
          column: child.contentColumn,
          shift: after.contentColumn - child.contentColumn,
          from: indent,
          indent: moved,
        })
      }
      continue
    }
    const parsed = parseListMarker(line)
    if (
      parsed?.marker.kind !== 'ordered' ||
      parsed.marker.delimiter !== marker.delimiter
    )
      break

    const current = parsed.marker
    const numberEnd =
      lineStart + current.indent.length + current.numberText.length
    // A selected sibling is lifted next. It takes no padding, so its own children stay put,
    // and under an item that starts a new list it keeps its number until then.
    if (selected && !lifted.continues) break
    // Markdown reads an item short of the content column above it as a sibling, not a child.
    padding ??= selected
      ? ''
      : ' '.repeat(Math.max(0, lifted.contentColumn - baseWidth))
    // Padding must not carry the item into a line above it that it was never nested under.
    const padded = current.indent + padding
    const indent = open.some((item) => padded.startsWith(item.to))
      ? current.indent
      : padded
    open.length = 0
    const replacement = current.numberText.startsWith('0')
      ? String(expected).padStart(current.numberText.length, '0')
      : String(expected)
    if (indent !== current.indent || replacement !== current.numberText) {
      parts.push(value.slice(copiedUntil, lineStart), indent, replacement)
      copiedUntil = numberEnd
      // Lines nested short of the item's content column keep their distance from its indent.
      const from = current.indent
      if (indent !== from)
        parents.push({
          column: baseWidth + 1,
          shift: padding.length,
          from,
          indent,
        })
      if (padding || replacement.length !== current.numberText.length) {
        const after = parseListMarker(
          indent + replacement + value.slice(numberEnd, lineEnd),
        )!
        const shift = after.contentColumn - parsed.contentColumn
        if (padding || shift)
          parents.push({ column: parsed.contentColumn, shift, from, indent })
      }
    }
    expected += 1
  }
  return parts.length === 0 ? null : { end: copiedUntil, text: parts.join('') }
}

export function inlineTokenRanges(
  value: string,
): Array<{ start: number; end: number }> {
  const ranges: Array<{ start: number; end: number }> = []
  let offset = 0
  for (const segment of splitComposerTokens(value)) {
    const end =
      offset + (segment.type === 'text' ? segment.text : segment.source).length
    if (segment.type !== 'text') ranges.push({ start: offset, end })
    offset = end
  }
  return ranges
}

export function isInsideInlineToken(
  tokens: ReturnType<typeof inlineTokenRanges>,
  cursor: number,
): boolean {
  return tokens.some((range) => cursor > range.start && cursor < range.end)
}

export function currentLine(
  value: string,
  cursor: number,
): { start: number; end: number; text: string } {
  const start = value.lastIndexOf('\n', cursor - 1) + 1
  const endIndex = value.indexOf('\n', cursor)
  const end = endIndex === -1 ? value.length : endIndex
  return { start, end, text: value.slice(start, end) }
}

export function* listMarkersAbove(
  value: string,
  lineStart: number,
  tokens: ReturnType<typeof inlineTokenRanges>,
): Generator<ParsedListMarker> {
  let tokenIndex = tokens.length - 1
  while (lineStart > 0) {
    const lineEnd = lineStart - 1
    lineStart = value.lastIndexOf('\n', lineEnd - 1) + 1
    // A newline inside a chip does not start a list item.
    for (let token = tokens[tokenIndex]; token; token = tokens[tokenIndex]) {
      if (token.start >= lineStart) tokenIndex -= 1
      else if (token.end > lineStart)
        lineStart = value.lastIndexOf('\n', token.start - 1) + 1
      else break
    }
    const line = value.slice(lineStart, lineEnd)
    const parsed = parseListMarker(line)
    if (parsed) yield parsed
    else if (!continuesListItem(line) || parseOpeningFence(line)) return
  }
}

export function parentMarker(
  value: string,
  lineStart: number,
  marker: ListMarker,
  tokens: ReturnType<typeof inlineTokenRanges>,
): ListMarker | null {
  const width = indentWidth(marker.indent)
  for (const above of listMarkersAbove(value, lineStart, tokens)) {
    if (indentWidth(above.marker.indent) < width) return above.marker
  }
  return null
}

export function nestedNumber(
  marker: ListMarker,
  previousChild: ListMarker | undefined,
): { replacedLength: number; text: string } {
  if (marker.kind !== 'ordered') return { replacedLength: 0, text: '' }
  const continues =
    previousChild?.kind === 'ordered' &&
    previousChild.delimiter === marker.delimiter
  return {
    replacedLength: marker.numberText.length,
    text: continues
      ? nextOrderedMarkerText(
          `${previousChild.numberText}${marker.delimiter}`,
        ).slice(0, -1)
      : '1',
  }
}
