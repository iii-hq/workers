// From T3 Code (MIT), see ade/NOTICE.
import type { FileDiffMetadata, SelectedLineRange } from '@pierre/diffs'
import type { ChangedFile, OnLines } from '../../types'
import { parsePatch } from './patch'
import type { DraftComment, ReadDiff } from './review-drafts'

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

/** Where a line stands in the viewer: an unchanged one on the new side. */
export function placeOf(line: DiffLine): Place {
  return line.new === undefined
    ? { side: 'deletions', line: line.old ?? 0 }
    : { side: 'additions', line: line.new }
}

/** The same for the lines of a conversation; `null` for one on a whole file. */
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

/** What the lines say, on one side where both ends have it. */
function textOf(span: readonly DiffLine[]): string {
  const [first, last] = [span[0], span[span.length - 1]]
  const side = (['new', 'old'] as const).find(
    (one) => first[one] !== undefined && last[one] !== undefined,
  )
  return span
    .filter((line) => !side || line[side] !== undefined)
    .map(({ text }) => text)
    .join('')
}

/**
 * What a comment on the selected lines is on, for the service, and what they
 * say. `null` when they aren't all in one hunk: no service takes a comment
 * there.
 */
export function onOf(
  file: ChangedFile,
  range: SelectedLineRange,
  read: ReadDiff,
): { on: OnLines; lines: string } | null {
  // From the whole patch: with whitespace hidden, a changed pair looks like
  // an unchanged line.
  const all = linesOf(parsePatch(file))
  const indexOf = (side: Side | undefined, number: number) =>
    all.findIndex((line) =>
      side === 'deletions' ? line.old === number : line.new === number,
    )
  const one = indexOf(range.side, range.start)
  const other = indexOf(range.endSide ?? range.side, range.end)
  if (one < 0 || other < 0) return null
  const span = all.slice(Math.min(one, other), Math.max(one, other) + 1)
  const first = span[0]
  const last = span[span.length - 1]
  if (first.hunk !== last.hunk) return null
  const on: OnLines = {
    path: file.path,
    head_sha: read.head_sha,
    ...(file.was && file.was !== file.path ? { old_path: file.was } : {}),
    ...(read.version ? { version: read.version } : {}),
    ...(last.old === undefined ? {} : { old_line: last.old }),
    ...(last.new === undefined ? {} : { new_line: last.new }),
  }
  if (first !== last) {
    // On the last one's side, or on the only one it has: all that is marked
    // is sent.
    if (last.old !== undefined || first.new === undefined)
      on.start_old_line = first.old
    if (last.new !== undefined || first.old === undefined)
      on.start_new_line = first.new
  }
  return { on, lines: textOf(span) }
}

/**
 * The same lines in the diff on the screen, for a comment written on another
 * one; `null` when they no longer say the same.
 */
export function placeAgain(
  file: ChangedFile,
  { on, lines }: Pick<DraftComment, 'on' | 'lines'>,
  read: ReadDiff,
): OnLines | null {
  const end = anchorOf(on)
  if (!end || lines === undefined) return null
  const start = startOf(on) ?? end
  const range = {
    start: start.line,
    side: start.side,
    end: end.line,
    endSide: end.side,
  }
  const now = onOf(file, range, read)
  return now?.lines === lines ? now.on : null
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
