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
      if (HUNK_HEADER.test(line)) {
        inHunk = isDiff = true
        continue
      }
      if (!DIFF_OR_LIST.test(line)) break
      const run = inHunk ? undefined : FENCE_OPEN.exec(line)?.[1]
      if (run === undefined) {
        isDiff ||= DIFF_SIGN.test(line)
        continue
      }
      // Below a header a fence is a line of the file. So is one behind the one
      // space of a context line, but for a whole block that no diff can hold.
      if (!isDiff || line[1] !== '`') break
      const close = fenceClose(lines, i, run)
      if (!lines[close]?.startsWith(' `')) continue
      const inDiff = (each: string) =>
        DIFF_OR_LIST.test(each) || HUNK_HEADER.test(each)
      if (!lines.slice(i, close).every(inDiff)) break
      i = close
    }
    if (isDiff) for (let at = start; at < i; at++) found.add(at)
    if (i === lines.length) break
    const fence = FENCE_OPEN.exec(lines[i])
    i = fence ? fenceClose(lines, i, fence[1]) + 1 : i + 1
  }
  return found
}
