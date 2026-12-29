import { FENCE_OPEN, fenceClose } from './fence'

/** `@@ -1,4 +1,5 @@`, and the `@@@` of a merge. */
const HUNK_HEADER = /^@@+ -\d.* @@/

/** What can stand in a hunk, or in a list. Any other line ends both. */
const DIFF_OR_LIST = /^(?:\r?$|[ +\\-]|\* |\d{1,9}\. )/

/** `+ a`, `+a` or `-a`: a list hardly ever has one, a diff nearly always. */
const DIFF_SIGN = /^(?:\+| +\+ |-[^\s-])/

/**
 * The lines of `lines` that are, or may be, a diff. Read as a list, a `+ `
 * comes back as `- `: an added line as a removed one. So lines that can be
 * both are a diff when they stand below a hunk's header or one of them has a
 * sign of a diff. If they were a list, they are still sent as written.
 */
export function diffLines(lines: readonly string[]): ReadonlySet<number> {
  const found = new Set<number>()
  let i = 0
  while (i < lines.length) {
    const start = i
    let inHunk = false
    let isDiff = false
    for (; i < lines.length; i++) {
      const line = lines[i]
      if (HUNK_HEADER.test(line)) inHunk = isDiff = true
      else if (!DIFF_OR_LIST.test(line)) break
      // Below a header, or behind the one space of a context line, a fence is
      // a line of the file.
      else if (FENCE_OPEN.test(line) && !inHunk && !(isDiff && line[1] === '`'))
        break
      else isDiff ||= DIFF_SIGN.test(line)
    }
    if (isDiff) for (let at = start; at < i; at++) found.add(at)
    if (i === lines.length) break
    const fence = FENCE_OPEN.exec(lines[i])
    i = fence ? fenceClose(lines, i, fence[1]) + 1 : i + 1
  }
  return found
}
