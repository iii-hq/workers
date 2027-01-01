// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import {
  continuesListItem,
  findClosingFence,
  parseOpeningFence,
} from './line-syntax'
import {
  type ComposerListEdit,
  currentLine,
  indentWidth,
  inlineTokenRanges,
  isInsideInlineToken,
  type ListMarker,
  listMarkersAbove,
  nestedNumber,
  parentMarker,
  parseListMarker,
  renumberFollowingItems,
} from './list-continuation'

function isValidRange(value: string, start: number, end: number): boolean {
  return (
    Number.isInteger(start) &&
    Number.isInteger(end) &&
    0 <= start &&
    start <= end &&
    end <= value.length
  )
}

// Walks from one line's start to the start of the line `lines` below it, or above when negative.
function lineStartFrom(value: string, start: number, lines: number): number {
  for (; lines > 0; lines -= 1) start = value.indexOf('\n', start) + 1
  for (; lines < 0; lines += 1)
    start = start < 2 ? 0 : value.lastIndexOf('\n', start - 2) + 1
  return start
}

// Applies a one-line edit to every list line the selection touches, as a single edit. A line
// whose parent is also selected moves by its parent's shift, keeping nesting inside the
// selection. The other lines are edited shallowest first: a deeper one can only sit above a
// shallower one, so each still finds its original siblings and parent above it.
function editSelectedLines(
  value: string,
  start: number,
  end: number,
  editLine: (
    value: string,
    cursor: number,
    selectedEnd: number,
    tokens?: ReturnType<typeof inlineTokenRanges>,
  ) => ComposerListEdit | null,
): ComposerListEdit | null {
  const tokens = inlineTokenRanges(value)
  const roots: Array<{ index: number; width: number }> = []
  const children: Array<{
    index: number
    width: number
    parent: number
    root: number
    /** Its tab makes it no child of a narrower item above, which spaces would:
     *  what stands behind the parent's own indent, kept as it is. */
    behind: string | null
  }> = []
  const open: Array<{
    index: number
    width: number
    root: number
    indent: string
    literal: boolean
  }> = []
  let flatBullets = true
  let endLine = 0
  let endFromLineEnd = 0
  let endAtLineStart = false
  let lastSelected = 0
  // The last line of the code block a line is in, which can begin above the selection.
  let codeEnd = -1
  const lines = value.split('\n')
  const originalStarts: number[] = []
  for (let lineStart = 0, index = 0; lineStart <= value.length; index += 1) {
    originalStarts.push(lineStart)
    const nextBreak = value.indexOf('\n', lineStart)
    const lineEnd = nextBreak === -1 ? value.length : nextBreak
    if (lineStart <= end && end <= lineEnd) {
      endLine = index
      endFromLineEnd = lineEnd - end
      endAtLineStart = end === lineStart
    }
    const inToken = isInsideInlineToken(tokens, lineStart)
    const opening =
      index > codeEnd && !inToken ? parseOpeningFence(lines[index]!) : null
    if (opening) {
      const close = findClosingFence(lines, index, opening)
      if (close !== null) codeEnd = close < 0 ? lines.length : close
    }
    const inCode = index <= codeEnd
    // A selection ending at the start of a line does not select that line.
    if (lineEnd >= start && lineStart < end) {
      lastSelected = index
      const parsed = inCode ? null : parseListMarker(lines[index]!)
      if (parsed && (parsed.marker.indent || parsed.marker.kind === 'ordered'))
        flatBullets = false
      if (!parsed || inToken) {
        if (parsed || inCode || !continuesListItem(lines[index]!))
          open.length = 0
      } else {
        const { indent } = parsed.marker
        const width = indentWidth(indent)
        // A draft is read by what an indent starts with, not by how wide it is,
        // which differs once there is a tab in one of them.
        const isUnder = (above: (typeof open)[number]) =>
          above.width < width &&
          (!(above.indent + indent).includes('\t') ||
            indent.startsWith(above.indent))
        let literal = false
        while (open.length > 0) {
          const above = open[open.length - 1]!
          if (isUnder(above)) break
          literal ||= above.width < width
          open.pop()
        }
        const parent = open[open.length - 1]
        literal ||= parent?.literal === true
        if (parent)
          children.push({
            index,
            width,
            parent: parent.index,
            root: parent.root,
            behind: literal ? indent.slice(parent.indent.length) : null,
          })
        else roots.push({ index, width })
        open.push({
          index,
          width,
          root: parent?.root ?? index,
          indent,
          literal,
        })
      }
    }
    if (nextBreak === -1 || lineStart > end) break
    lineStart = nextBreak + 1
  }
  // Only a token spanning a line break affects a line edit; an earlier edit can only create one
  // from a multiline file link (`%0a`) or a quoted `@"` mention.
  const mayHaveMultilineToken =
    tokens.some((token) =>
      value.slice(token.start, token.end).includes('\n'),
    ) ||
    (value.includes('](') && /%0a/i.test(value)) ||
    value.includes('@"')
  const lineTokens = mayHaveMultilineToken ? undefined : []
  let next = value
  // An edit never moves its own line's start or any above it, so the last edited line stays a
  // valid place to walk from. Walking from the top for every line is quadratic.
  let known = { index: 0, start: 0 }
  const nextLineStart = (index: number) =>
    lineStartFrom(next, known.start, index - known.index)
  const shifts = new Map<number, number>()
  // Children follow their parent's content column, which moves further than its indent when
  // renumbering widens or narrows the marker (9. -> 10.).
  const contentColumnAt = (text: string, lineStart: number) =>
    parseListMarker(currentLine(text, lineStart).text)?.contentColumn ?? 0
  // Shifts are measured from the original text, where children's widths were recorded, because
  // an earlier edit can already have moved a line by renumbering its siblings.
  const shiftAt = (index: number) =>
    contentColumnAt(next, nextLineStart(index)) -
    contentColumnAt(value, originalStarts[index]!)
  const editAt = (index: number) => {
    const lineStart = nextLineStart(index)
    known = { index, start: lineStart }
    const selectedEnd = currentLine(next, nextLineStart(lastSelected)).end
    const edit = editLine(next, lineStart, selectedEnd, lineTokens)
    if (!edit) return
    next = next.slice(0, edit.start) + edit.replacement + next.slice(edit.end)
    shifts.set(index, shiftAt(index))
  }
  const moveChild = (child: (typeof children)[number]) => {
    const shift = shifts.get(child.parent)
    if (shift === undefined) {
      editAt(child.index)
      return
    }
    if (shift === 0 && child.behind === null) {
      shifts.set(child.index, 0)
      return
    }
    const lineStart = nextLineStart(child.index)
    known = { index: child.index, start: lineStart }
    const indentEnd =
      lineStart + (next.slice(lineStart).match(/^[ \t]*/)?.[0].length ?? 0)
    const parentIndent =
      parseListMarker(currentLine(next, nextLineStart(child.parent)).text)
        ?.marker.indent ?? ''
    next =
      next.slice(0, lineStart) +
      (child.behind === null
        ? ' '.repeat(Math.max(0, child.width + shift))
        : parentIndent + child.behind) +
      next.slice(indentEnd)
    // Tab padding after the marker can widen or narrow as the line moves, so descendants
    // follow this line's own content column rather than its parent's shift.
    shifts.set(child.index, shiftAt(child.index))
  }
  // Children follow a root moved deeper at once, so a later sibling does not take one for
  // its previous sibling; after a root moves shallower they wait, so none looks like a parent.
  const movedDeeper = (root: number) => (shifts.get(root) ?? 0) > 0
  // Each later top-level bullet finds the one above it already moved and takes its indent;
  // after a non-list line it finds no sibling and takes two spaces. Only the first needs a scan.
  const first = roots[0]
  if (
    editLine === indentListLine &&
    lineTokens &&
    tokens.length === 0 &&
    flatBullets &&
    first
  ) {
    editAt(first.index)
    const lines = next.split('\n')
    let indent = lines[first.index]!.match(/^[ \t]*/)![0]
    for (let root = 1; root < roots.length; root += 1) {
      const { index } = roots[root]!
      const between = lines.slice(roots[root - 1]!.index + 1, index)
      if (!between.every(continuesListItem)) indent = '  '
      lines[index] = indent + lines[index]
    }
    next = lines.join('\n')
  } else {
    roots.sort(
      (left, right) => left.width - right.width || left.index - right.index,
    )
    for (const root of roots) {
      editAt(root.index)
      if (!movedDeeper(root.index)) continue
      for (const child of children)
        if (child.root === root.index) moveChild(child)
    }
    for (const child of children) if (!movedDeeper(child.root)) moveChild(child)
  }
  if (next === value) return null
  let prefix = 0
  while (prefix < value.length && value[prefix] === next[prefix]) prefix += 1
  let suffix = 0
  while (
    suffix < value.length - prefix &&
    suffix < next.length - prefix &&
    value[value.length - 1 - suffix] === next[next.length - 1 - suffix]
  ) {
    suffix += 1
  }
  const endLineStart = nextLineStart(endLine)
  const endLineBreak = next.indexOf('\n', endLineStart)
  const endLineEnd = endLineBreak === -1 ? next.length : endLineBreak
  return {
    start: prefix,
    end: value.length - suffix,
    replacement: next.slice(prefix, next.length - suffix),
    cursorAfter: endAtLineStart
      ? endLineStart
      : Math.max(endLineStart, endLineEnd - endFromLineEnd),
  }
}

export function listIndentForTab(
  value: string,
  start: number,
  end: number,
): ComposerListEdit | null {
  if (!isValidRange(value, start, end)) return null
  if (start !== end) return editSelectedLines(value, start, end, indentListLine)
  return editItemAt(value, start, indentListLine)
}

export function listOutdentForTab(
  value: string,
  start: number,
  end: number,
): ComposerListEdit | null {
  if (!isValidRange(value, start, end)) return null
  if (start !== end)
    return editSelectedLines(value, start, end, outdentListLine)
  return editItemAt(value, start, outdentListLine)
}

/** From a line that goes on in an item, Tab moves the item, and the caret stays. */
function editItemAt(
  value: string,
  cursor: number,
  editLine: (value: string, cursor: number) => ComposerListEdit | null,
): ComposerListEdit | null {
  const line = currentLine(value, cursor)
  let item = line
  let below = 0
  while (item.start > 0 && continuesListItem(item.text)) {
    item = currentLine(value, item.start - 1)
    below += 1
  }
  if (below === 0) return editLine(value, cursor)
  const edit = editLine(value, item.start)
  if (!edit) return null
  const next =
    value.slice(0, edit.start) + edit.replacement + value.slice(edit.end)
  const { end } = currentLine(next, lineStartFrom(next, item.start, below))
  return { ...edit, cursorAfter: end - (line.end - cursor) }
}

function indentListLine(
  value: string,
  start: number,
  selectedEnd = 0,
  knownTokens?: ReturnType<typeof inlineTokenRanges>,
): ComposerListEdit | null {
  const line = currentLine(value, start)
  const parsed = parseListMarker(line.text)
  if (!parsed) return null
  const tokens = knownTokens ?? inlineTokenRanges(value)
  if (isInsideInlineToken(tokens, start)) return null
  const { marker } = parsed
  const width = indentWidth(marker.indent)
  let previousChild: ListMarker | undefined
  for (const above of listMarkersAbove(value, line.start, tokens)) {
    const aboveWidth = indentWidth(above.marker.indent)
    if (aboveWidth < width) break
    if (aboveWidth > width) {
      if (!previousChild || aboveWidth < indentWidth(previousChild.indent)) {
        previousChild = above.marker
      }
      continue
    }
    const indent =
      previousChild?.indent ??
      above.marker.indent + ' '.repeat(above.contentColumn - aboveWidth)
    const number = nestedNumber(marker, previousChild)
    const replacedEnd =
      line.start + marker.indent.length + number.replacedLength
    const replacement = indent + number.text
    const cursorAfter =
      start < replacedEnd
        ? line.start + indent.length
        : start - replacedEnd + line.start + replacement.length
    let following: { end: number; text: string } | null = null
    if (marker.kind === 'ordered') {
      const renumbered = renumberFollowingItems(
        value,
        line.end,
        marker,
        tokens,
        Number.parseInt(marker.numberText, 10),
      )
      const adopted = renumberFollowingItems(
        value,
        line.end,
        { ...marker, indent, numberText: number.text },
        tokens,
        Number.parseInt(number.text, 10) + 1,
        { contentColumn: 0, shift: 0, selectedEnd, continues: true },
        width,
      )
      following =
        adopted && renumbered
          ? {
              end: renumbered.end,
              text:
                adopted.text + renumbered.text.slice(adopted.end - line.end),
            }
          : (adopted ?? renumbered)
    }
    if (following) {
      return {
        start: line.start,
        end: following.end,
        replacement:
          replacement + value.slice(replacedEnd, line.end) + following.text,
        cursorAfter,
      }
    }
    return { start: line.start, end: replacedEnd, replacement, cursorAfter }
  }
  return {
    start: line.start,
    end: line.start,
    replacement: '  ',
    cursorAfter: start + 2,
  }
}

function outdentListLine(
  value: string,
  start: number,
  selectedEnd = 0,
  knownTokens?: ReturnType<typeof inlineTokenRanges>,
): ComposerListEdit | null {
  const line = currentLine(value, start)
  const parsed = parseListMarker(line.text)
  if (!parsed?.marker.indent) return null
  const tokens = knownTokens ?? inlineTokenRanges(value)
  if (isInsideInlineToken(tokens, start)) return null
  const { marker } = parsed
  const parent = parentMarker(value, line.start, marker, tokens)
  // With no parent above, undo one step of Tab's two-space fallback.
  const indent = parent?.indent ?? marker.indent.replace(/^(?:\t| {1,2})/, '')
  const continues =
    parent?.kind === 'ordered' &&
    marker.kind === 'ordered' &&
    parent.delimiter === marker.delimiter
  const number = continues
    ? nestedNumber(marker, parent)
    : { replacedLength: 0, text: '' }
  const replacedEnd = line.start + marker.indent.length + number.replacedLength
  const replacement = indent + number.text
  const cursorAfter =
    start < replacedEnd
      ? line.start + indent.length
      : start - replacedEnd + line.start + replacement.length
  const renumbered = continues
    ? renumberFollowingItems(value, line.end, parent, tokens)
    : null
  const { contentColumn } = parseListMarker(
    replacement + value.slice(replacedEnd, line.end),
  )!
  // The lifted item's later siblings now nest under it, so their numbers restart at 1 and
  // they reach its content column.
  const leftBehind =
    marker.kind === 'ordered'
      ? renumberFollowingItems(value, line.end, marker, tokens, 1, {
          contentColumn,
          shift: contentColumn - parsed.contentColumn,
          selectedEnd,
          continues,
        })
      : null
  // The parent's renumbering skips those deeper lines, so its edits start after these.
  const following =
    leftBehind && renumbered
      ? {
          end: renumbered.end,
          text:
            leftBehind.text + renumbered.text.slice(leftBehind.end - line.end),
        }
      : (leftBehind ?? renumbered)
  if (following) {
    return {
      start: line.start,
      end: following.end,
      replacement:
        replacement + value.slice(replacedEnd, line.end) + following.text,
      cursorAfter,
    }
  }
  return { start: line.start, end: replacedEnd, replacement, cursorAfter }
}
