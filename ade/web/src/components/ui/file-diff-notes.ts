import type { ParsedFileDiff } from '@/lib/file-diff-parse'

/** The one line end a text uses, or null without one or with both. */
function lineEnd(text: string): 'LF' | 'CRLF' | null {
  if (!text.includes('\n')) return null
  if (!text.includes('\r\n')) return 'LF'
  return /(^|[^\r])\n/.test(text) ? null : 'CRLF'
}

/** Whether a changed line looks the same on both sides. */
function onlyLineEndDiffers({
  hunks,
  deletionLines,
  additionLines,
}: ParsedFileDiff['fileDiff']): boolean {
  return hunks.some(({ hunkContent }) =>
    hunkContent.some((part) => {
      if (part.type !== 'change') return false
      for (let i = 0; i < Math.min(part.deletions, part.additions); i++) {
        const before = deletionLines[part.deletionLineIndex + i]
        const after = additionLines[part.additionLineIndex + i]
        // Both end here: a lost last line end has a mark of its own. In a coarse
        // diff the same line can stand on both sides.
        if (
          before !== after &&
          before.endsWith('\n') &&
          after.endsWith('\n') &&
          before.replace(/\r?\n$/, '') === after.replace(/\r?\n$/, '')
        )
          return true
      }
      return false
    }),
  )
}

/** What a diff has to say about itself: what it leaves out, and why every
 * line may look changed. */
export function fileDiffNotes({
  parsed: { fileDiff, simplified, tokenizeMaxLineLength, hidden },
  oldText,
  newText,
  marksWords,
  editsAbove,
}: {
  parsed: ParsedFileDiff
  oldText: string
  newText: string
  marksWords: boolean
  editsAbove: boolean
}): string[] {
  const notes: string[] = []
  const before = lineEnd(oldText)
  const after = lineEnd(newText)
  if (hidden === null && before && after && before !== after)
    notes.push(`The line ends changed from ${before} to ${after}.`)
  else if (onlyLineEndDiffers(fileDiff))
    notes.push('In some lines only the line end changed.')
  if (simplified === 'lines')
    notes.push(
      'Too different to compare line by line. Everything between the first and the last change is shown as removed, then added.',
    )
  else if (simplified === 'words' && marksWords)
    notes.push('Too much changed to mark the changed words.')
  if (tokenizeMaxLineLength) notes.push('Long lines have no code colors.')
  if (editsAbove)
    notes.push(
      'Too much changed to edit in the diff. Edit the file here instead.',
    )
  if (hidden === 'all') notes.push('Only whitespace changed.')
  else if (hidden === 'some') notes.push('Whitespace changes are hidden.')
  return notes
}
