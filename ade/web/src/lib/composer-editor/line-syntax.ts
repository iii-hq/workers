// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

interface TaskLinePrefix {
  indent: string
  /** The `x` or `X` it is ticked with. */
  tick: string
  checked: boolean
  markerSpace: string
  contentSpace: string
}

function parseTaskPrefix(
  head: string,
): { prefix: TaskLinePrefix; markerLength: number } | null {
  const match = head.match(/^([ \t]*)-([ \t]+)\[([ xX])\]([ \t]*)/)
  if (!match) return null
  const after = head.slice(match[0].length)
  if (after.length > 0 && !match[4]) return null
  return {
    prefix: {
      indent: match[1] ?? '',
      tick: match[3] === 'X' ? 'X' : 'x',
      checked: match[3] !== ' ',
      markerSpace: match[2]!,
      contentSpace: match[4]!,
    },
    markerLength: match[0].length,
  }
}

export interface OpeningFence {
  /** The backticks, with the indentation before them. */
  fence: string
  language: string
  /** More than a language follows (`ts title="a.ts"`). */
  hasInfo: boolean
}

/**
 * Backticks only: `~~~` is prose, as in the classic composer, and so is a
 * sentence that begins with them ("``` is how code starts").
 */
export function parseOpeningFence(line: string): OpeningFence | null {
  const match = /^([ \t]*`{3,})([^`]*)$/.exec(line)
  if (!match) return null
  const language = match[2]!
  const hasInfo = !/^[\w+#.-]*$/.test(language.trim())
  if (hasInfo && /^\s/.test(language)) return null
  return { fence: match[1]!, language, hasInfo }
}

/**
 * The line that closes `opening`, found below `index`; -1 = it is not closed,
 * and null = it is prose. One with `hasInfo` must be closed before another
 * fence as long opens, or an edit further down could turn it into code.
 */
export function findClosingFence(
  lines: readonly string[],
  index: number,
  { fence, hasInfo }: OpeningFence,
): number | null {
  for (let at = index + 1; at < lines.length; at += 1) {
    const line = lines[at]!
    if (isClosingFence(line, fence)) return at
    if (hasInfo && opensInside(line, fence)) return null
  }
  return hasInfo ? null : -1
}

/** Whether `line` opens a fence that the one around it is not longer than. */
export function opensInside(line: string, fence: string): boolean {
  const inner = parseOpeningFence(line)
  return (
    inner !== null && fenceRun(inner.fence).length >= fenceRun(fence).length
  )
}

export function fenceRun(fence: string): string {
  return fence.trimStart()
}

const indentWidth = (line: string) =>
  /^[ \t]*/.exec(line)![0].replaceAll('\t', '    ').length

/** As in Markdown, up to three spaces further in than `fence` still closes it. */
export function isClosingFence(line: string, fence: string): boolean {
  const run = /^[ \t]*(`{3,})[ \t]*\r?$/.exec(line)?.[1]
  return (
    run !== undefined &&
    run.length >= fenceRun(fence).length &&
    indentWidth(line) <= indentWidth(fence) + 3
  )
}

export type ListLinePrefix =
  | ({ kind: 'task' } & TaskLinePrefix)
  | {
      kind: 'bullet' | 'ordered'
      indent: string
      marker: string
      space: string
    }

export function parseListPrefix(
  line: string,
): { prefix: ListLinePrefix; markerLength: number } | null {
  const task = parseTaskPrefix(line)
  if (task)
    return {
      prefix: { kind: 'task', ...task.prefix },
      markerLength: task.markerLength,
    }
  const ordered = /^([ \t]*)(\d{1,9}[.)])((?:[ \t]+)|$)/.exec(line)
  if (ordered) {
    return {
      prefix: {
        kind: 'ordered',
        indent: ordered[1]!,
        marker: ordered[2]!,
        space: ordered[3]!,
      },
      markerLength: ordered[0].length,
    }
  }
  const bullet = /^([ \t]*)([-*+])((?:[ \t]+)|$)/.exec(line)
  if (bullet) {
    return {
      prefix: {
        kind: 'bullet',
        indent: bullet[1]!,
        marker: bullet[2]!,
        space: bullet[3]!,
      },
      markerLength: bullet[0].length,
    }
  }
  return null
}

/** Whether `line` can go on in the list item above it: indented, and no item itself. */
export function continuesListItem(line: string): boolean {
  return /^[ \t]+\S/.test(line) && parseListPrefix(line) === null
}

export function listKey(prefix: ListLinePrefix): string {
  if (prefix.kind === 'task') return 'task'
  if (prefix.kind === 'ordered') return `ordered:${prefix.marker.slice(-1)}`
  return `bullet:${prefix.marker}`
}

export const LIST_NODE_NAMES = new Set([
  'taskList',
  'bulletList',
  'orderedList',
])

export const LIST_ITEM_NODE_NAMES = new Set(['taskItem', 'listItem'])
