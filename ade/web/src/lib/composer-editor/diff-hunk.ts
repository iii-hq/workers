// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { Node as ProseMirrorNode } from '@tiptap/pm/model'

export function paragraphText(node: ProseMirrorNode): string {
  return node.textBetween(0, node.content.size, undefined, '\ufffc')
}

/**
 * Tells, line after line, which ones are in a hunk of a pasted diff. Read as
 * Markdown its changed lines would be a list, and come back with other blanks.
 */
export function trackDiffHunk(lineAt: (index: number) => string | undefined) {
  // Context consumes a line from both ranges. Additions and deletions consume one.
  let oldLeft = 0
  let newLeft = 0
  let blankIsContext = false
  const take = (line: string) => {
    if (line === '' || line.startsWith(' ')) {
      oldLeft -= 1
      newLeft -= 1
    } else if (line.startsWith('-')) oldLeft -= 1
    else if (line.startsWith('+')) newLeft -= 1
    else return line.startsWith('\\ ')
    return true
  }
  // Git reads an empty line as context, because copying often drops its only space. One also
  // follows a cut-off hunk, so it is context only when the lines from it use up both ranges exactly.
  const completesFrom = (start: number) => {
    const left = [oldLeft, newLeft] as const
    let fits = true
    for (let index = start; fits && (oldLeft > 0 || newLeft > 0); index += 1) {
      const source = lineAt(index)
      fits =
        source !== undefined &&
        (source.includes('\n')
          ? source.split('\n').every(take)
          : take(source)) &&
        oldLeft >= 0 &&
        newLeft >= 0
    }
    ;[oldLeft, newLeft] = left
    return fits
  }
  const consume = (line: string, index: number, alone: boolean) => {
    const header = /^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@(?: |$)/.exec(line)
    if (header) {
      oldLeft = Number(header[1] ?? 1)
      newLeft = Number(header[2] ?? 1)
      blankIsContext = false
      return true
    }
    if (oldLeft + newLeft <= 0) return false
    if (line === '' && !blankIsContext)
      blankIsContext = alone && completesFrom(index)
    if ((line === '' && !blankIsContext) || !take(line)) oldLeft = newLeft = 0
    else if (oldLeft + newLeft >= 0) return true
    return false
  }
  return (index: number) => {
    const source = lineAt(index)
    if (source === undefined) return false
    if (!source.includes('\n')) return consume(source, index, true)
    // A paragraph can hold several lines.
    return source.split('\n').every((line) => consume(line, index, false))
  }
}

/** Reads only the empty and diff-like lines around each position, so typing a list marker never walks the draft. */
export function dropDiffHunkLines(
  doc: ProseMirrorNode,
  positions: Set<number>,
): void {
  // Any other block ends a hunk.
  const lineAt = (index: number) => {
    const node = doc.maybeChild(index)
    return node?.type.name === 'paragraph' ? paragraphText(node) : undefined
  }
  let scanned = 0
  for (const pos of [...positions].sort((a, b) => a - b)) {
    // Found with a line above it. Looking for its place takes long in a long paste.
    if (!positions.has(pos)) continue
    const $pos = doc.resolve(pos)
    if ($pos.depth !== 0 || $pos.index() < scanned) continue
    let header = $pos.index() - 1
    while (header >= scanned && /^(?:$|[ +\-\\])/.test(lineAt(header) ?? '.'))
      header -= 1
    scanned = $pos.index() + 1
    if (header < 0 || !lineAt(header)?.startsWith('@@ ')) continue
    const inHunk = trackDiffHunk(lineAt)
    let index = header
    let linePos = $pos.posAtIndex(header)
    while (inHunk(index)) {
      positions.delete(linePos)
      linePos += doc.child(index).nodeSize
      index += 1
    }
    scanned = Math.max(scanned, index)
  }
}

/** Whether the top-level line at `pos` is in a hunk. */
export function isInDiffHunk(doc: ProseMirrorNode, pos: number): boolean {
  const line = new Set([pos])
  dropDiffHunkLines(doc, line)
  return line.size === 0
}
