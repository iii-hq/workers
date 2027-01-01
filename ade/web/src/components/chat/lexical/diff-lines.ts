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
  // Looked up again only behind what was found: a paste can be all fences.
  const closes = new Map<string, number>()
  const closeOf = (at: number, run: string): number => {
    const known = closes.get(run) ?? -1
    if (known > at) return known
    const close = fenceClose(lines, at, run)
    closes.set(run, close)
    return close
  }
  let other = -1
  const nextOther = (at: number): number => {
    if (other >= at) return other
    for (other = at; other < lines.length; other++) {
      if (!DIFF_OR_LIST.test(lines[other]) && !HUNK_HEADER.test(lines[other]))
        break
    }
    return other
  }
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
      const close = closeOf(i, run)
      if (close === lines.length) continue
      const isOwn = lines[close].startsWith(' `')
      if (nextOther(i) < close) {
        // Behind an empty line, which a diff writes with its space.
        if (isOwn || /^\r?$/.test(lines[i - 1])) break
      } else if (isOwn) i = close
    }
    if (isDiff) for (let at = start; at < i; at++) found.add(at)
    if (i === lines.length) break
    const fence = FENCE_OPEN.exec(lines[i])
    i = fence ? fenceClose(lines, i, fence[1]) + 1 : i + 1
  }
  return found
}
