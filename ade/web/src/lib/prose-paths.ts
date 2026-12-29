import { type FileMentionRef, formatLineRange } from './file-mention-token'
import { fileShaped, parseMarkdownFileLink } from './markdown-file-link'

/** What may stand in front of a path: a space, a bracket, a quote, a dash. */
const MAY_PRECEDE = String.raw`\s([{<"'“„‘‚«‹—–→,;|（「、，；：`
/** One name in a path. The limits keep the search short in any text. */
const NAME = String.raw`[^\s/:"'\x60<>|*?\\,;、，；（）→—]{1,255}`

/**
 * An absolute path with a line, as reviews and compilers write it:
 * `/repo/src/greet.ts:12`, `:12-15` or `:12:5`, with at least one folder. A
 * number that goes on (`:12.5`, `:12/x`) is no line.
 */
const PATH_RE = new RegExp(
  String.raw`(?<![^${MAY_PRECEDE}])/(?:${NAME}/){1,64}${NAME}:\d+(?:[-–]\d+|:\d+)?(?![\w/]|[-–.:]\w)`,
  'gu',
)

const OPEN_END_RE = new RegExp(`(?:^|[${MAY_PRECEDE}])$`, 'u')

/** Whether a path may begin right after this text. */
export function pathMayFollow(text: string): boolean {
  return OPEN_END_RE.test(text)
}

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
    // `10.0.0.1` and `12.27` have an ending too, but no letter in it.
    if (ref && fileShaped(ref.path) && !/\.\d+$/.test(ref.path))
      found.push({ index: match.index, text, ref })
  }
  return found
}

/** `greet.ts:12` or `greet.ts:12-15`: what is shown instead of the path. */
export function shortPathLabel({ path, range }: FileMentionRef): string {
  const name = path.slice(path.lastIndexOf('/') + 1)
  return range ? `${name}:${formatLineRange(range)}` : name
}
