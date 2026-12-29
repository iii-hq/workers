/* A place in a file as compilers, editors and agents write it, pasted into a
   file search: `src/pty.rs:12`, `src/pty.rs:12:5`, `src/pty.rs:12-40`,
   `src/pty.rs#L12-L40`, `src/pty.rs(12,5)`. */

export interface FilePlace {
  /** 1-based, like the other two. */
  line: number
  column?: number
  /** Never above `line`. */
  endLine?: number
}

const PLACE =
  /^(?<path>.+?)(?::(?<line>\d+)(?:[-–](?<end>\d+)|:(?<column>\d+)(?:[-–:]\d+)?)?:?|#L(?<hashLine>\d+)(?:C(?<hashColumn>\d+))?(?:[-–]L?(?<hashEnd>\d+)(?:C\d+)?)?|(?<=\.\w+)\((?<tscLine>\d+),\s*(?<tscColumn>\d+)\):?|:)$/

/** What to search for, and where the file opens. A path in `root` is named from
    there, the way the search sees it. */
export function splitFilePlace(query: string, root: string | null): { path: string; place?: FilePlace } {
  const text = query.trim()
  const found = PLACE.exec(text)?.groups
  let path = found?.path ?? text
  const within = root === null || root.endsWith('/') ? root : `${root}/`
  if (within !== null && path.startsWith(within)) path = path.slice(within.length)
  else if (path.startsWith('./')) path = path.slice(2)
  if (path === '') return { path: text }
  if (!found) return { path }

  const number = (digits: string | undefined) => {
    const value = Number(digits)
    return Number.isSafeInteger(value) && value > 0 ? value : undefined
  }
  const from = number(found.line ?? found.hashLine ?? found.tscLine)
  if (from === undefined) return { path }
  const to = number(found.end ?? found.hashEnd)
  const column = number(found.column ?? found.hashColumn ?? found.tscColumn)
  return {
    path,
    place: {
      line: to === undefined ? from : Math.min(from, to),
      ...(to === undefined ? {} : { endLine: Math.max(from, to) }),
      ...(column === undefined ? {} : { column }),
    },
  }
}
