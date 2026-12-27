// From T3 Code (MIT), see ade/NOTICE.
import type { FileDiffMetadata, SelectedLineRange } from '@pierre/diffs'
import type { OnLines } from '../../types'

type Side = NonNullable<SelectedLineRange['side']>

interface Place {
  side: Side
  line: number
}

/** Only lines of a hunk can hold a conversation. */
export function isInDiff(
  diff: FileDiffMetadata,
  { side, line }: Place,
): boolean {
  return diff.hunks.some((hunk) =>
    side === 'deletions'
      ? line >= hunk.deletionStart &&
        line < hunk.deletionStart + hunk.deletionCount
      : line >= hunk.additionStart &&
        line < hunk.additionStart + hunk.additionCount,
  )
}

/** A line of the diff: an added one has no old number, a removed no new. */
export interface DiffLine {
  hunk: number
  old?: number
  new?: number
  text: string
}

export function linesOf(diff: FileDiffMetadata): DiffLine[] {
  return diff.hunks.flatMap((hunk, index) => {
    let before = hunk.deletionStart
    let after = hunk.additionStart
    return hunk.hunkContent.flatMap((part): DiffLine[] => {
      const oldText = (at: number) =>
        diff.deletionLines[part.deletionLineIndex + at] ?? ''
      const newText = (at: number) =>
        diff.additionLines[part.additionLineIndex + at] ?? ''
      if (part.type === 'context')
        return Array.from({ length: part.lines }, (_, at) => ({
          hunk: index,
          old: before++,
          new: after++,
          text: newText(at),
        }))
      return [
        ...Array.from({ length: part.deletions }, (_, at) => ({
          hunk: index,
          old: before++,
          text: oldText(at),
        })),
        ...Array.from({ length: part.additions }, (_, at) => ({
          hunk: index,
          new: after++,
          text: newText(at),
        })),
      ]
    })
  })
}

/** Where a conversation stands in the viewer: at a line of the new side when it
 * has one there; `null` for one on a whole file. */
export function anchorOf(on: OnLines): Place | null {
  if (on.new_line != null) return { side: 'additions', line: on.new_line }
  if (on.old_line != null) return { side: 'deletions', line: on.old_line }
  return null
}

/** The first of several lines: on the last one's side where it has one there. */
function startOf(on: OnLines): Place | null {
  const { new_line, start_new_line, start_old_line } = on
  const added: Place | null =
    start_new_line == null ? null : { side: 'additions', line: start_new_line }
  const removed: Place | null =
    start_old_line == null ? null : { side: 'deletions', line: start_old_line }
  return new_line != null ? (added ?? removed) : (removed ?? added)
}

/** `line 12`, `lines 8 to 12`, or `old line 8 to line 12`. */
export function lineWords(on: OnLines): string {
  const end = anchorOf(on)
  if (!end) return ''
  const start = startOf(on) ?? end
  const old = ({ side }: Place) => (side === 'deletions' ? 'old ' : '')
  const last = `${old(end)}line ${end.line}`
  if (start.side !== end.side)
    return `${old(start)}line ${start.line} to ${last}`
  return start.line === end.line
    ? last
    : `${old(end)}lines ${start.line} to ${end.line}`
}

/**
 * The file before the change, from the file after it: outside of the hunks
 * both are the same, so one read is enough to open the lines around them.
 */
export function oldTextOf(diff: FileDiffMetadata, newText: string): string {
  const lines = newText.match(/[^\n]*\n|[^\n]+$/g) ?? []
  const out: string[] = []
  let at = 0
  let index = 0
  for (const hunk of diff.hunks) {
    // An empty side names the line before it.
    const start = hunk.additionStart - (hunk.additionCount > 0 ? 1 : 0)
    out.push(...lines.slice(at, start))
    out.push(...diff.deletionLines.slice(index, index + hunk.deletionCount))
    index += hunk.deletionCount
    at = start + hunk.additionCount
  }
  out.push(...lines.slice(at))
  return out.join('')
}
