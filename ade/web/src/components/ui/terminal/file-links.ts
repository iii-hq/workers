import { isTerminalUrl, resolveTerminalLinkTarget } from './src/links'
import { parseFileUrlHref, splitFilePathPosition } from './src/shared/fileLinks'
import { isAbsolutePath } from './src/shared/path'

/** A file that a line of output names, and where in it. */
export interface TerminalFileTarget {
  path: string
  line?: number
  column?: number
}

/** What a page gives its terminal so that file paths in the output open. */
export interface TerminalFiles {
  /** Where the paths without a leading `/` start. */
  folder: string
  /** Whether that is a file. Asked for a path the pointer is on, or that was
      clicked, and never for one that only stands in the output. */
  exists: (path: string) => Promise<boolean>
  /** Open it. Called only for a click on a path that `exists`. */
  open: (target: TerminalFileTarget) => void
}

/** `a/./b/../c` as `a/c`: the page compares paths, it doesn't walk them. */
function withoutDots(path: string): string {
  if (!path.startsWith('/')) return path
  const parts: string[] = []
  for (const part of path.split('/')) {
    if (part === '..') parts.pop()
    else if (part !== '' && part !== '.') parts.push(part)
  }
  return `/${parts.join('/')}`
}

/** The file `text` names from `folder`, or null when it can't name one. */
export function terminalFileTarget(
  text: string,
  folder: string,
): TerminalFileTarget | null {
  if (isTerminalUrl(text)) return null
  const target = resolveTerminalLinkTarget(text, folder)
  const uri = parseFileUrlHref(target)
  let named = uri?.path ?? target
  if (uri) {
    try {
      named = decodeURIComponent(uri.path)
    } catch {
      // The name has no UTF-8 spelling: as it stands is all there is.
    }
  }
  // A URI's path is the whole name, and only its hash a position.
  const { line, column } = splitFilePathPosition(uri ? '' : named, uri?.hash)
  const path = uri ? named : splitFilePathPosition(named).path
  // Another machine's file, or a home folder nobody knows.
  if (!isAbsolutePath(path) || path.startsWith('\\\\')) return null
  return {
    path: withoutDots(path),
    ...(line ? { line } : {}),
    ...(line && column ? { column } : {}),
  }
}

/**
 * Which file links of a terminal are real. A path in the output is only words
 * until the page has said that the file is there, so it looks like a link, and
 * opens, only then.
 */
export function createFileLinks(
  files: () => TerminalFiles | undefined,
  onKnown: () => void,
) {
  let known = new Set<string>()
  let hover = 0
  const check = async (text: string): Promise<boolean> => {
    const current = files()
    const target = current && terminalFileTarget(text, current.folder)
    if (!target) return false
    return current.exists(target.path).catch(() => false)
  }
  return {
    isKnown: (text: string) => known.has(text),
    check,
    /** The pointer rests on `texts`, the first of which that is a file counts. */
    async hover(texts: readonly string[]): Promise<void> {
      const mine = ++hover
      known = new Set()
      for (const text of texts) {
        const there = await check(text)
        if (mine !== hover) return
        if (!there) continue
        known.add(text)
        onKnown()
        return
      }
    },
    open(text: string): void {
      const current = files()
      const target = current && terminalFileTarget(text, current.folder)
      if (target) current.open(target)
    },
  }
}
