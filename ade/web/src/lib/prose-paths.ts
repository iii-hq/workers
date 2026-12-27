import { type FileMentionRef, formatLineRange } from './file-mention-token'
import { parseMarkdownFileLink } from './markdown-file-link'

/**
 * An absolute path with a line, as reviews and compilers write it:
 * `/repo/src/greet.ts:12`, `:12-15` or `:12:5`. At least one folder, and no
 * letter, `:` or `/` in front, so that a web address or a relative path never
 * counts. A number that goes on (`:12.5`, `:12/x`) is no line.
 */
const PATH_RE =
  /(?<![^\s([{<"'“‘«—–,;|])\/(?:[^\s/:"'`<>|*?\\]+\/)+[^\s/:"'`<>|*?\\]+:\d+(?:[-–]\d+|:\d+)?(?![\w/]|[-–.:]\w)/gu

export interface ProsePath {
  index: number
  text: string
  ref: FileMentionRef
}

/** The files with a line that running text names by their whole path. */
export function findProsePaths(value: string): ProsePath[] {
  if (!/\/[^\s/]+:\d/.test(value)) return []
  const found: ProsePath[] = []
  for (const match of value.matchAll(PATH_RE)) {
    const text = match[0]
    // Parsed as a link's address, where `%` and `#` mean something: here they
    // are letters of the name.
    const ref = parseMarkdownFileLink(
      text.replace(/[%#]/g, (char) => encodeURIComponent(char)),
    )
    if (ref && /\.[\w-]+$/.test(ref.path))
      found.push({ index: match.index, text, ref })
  }
  return found
}

/** `greet.ts:12` or `greet.ts:12-15`: what is shown instead of the path. */
export function shortPathLabel({ path, range }: FileMentionRef): string {
  const name = path.slice(path.lastIndexOf('/') + 1)
  return range ? `${name}:${formatLineRange(range)}` : name
}
