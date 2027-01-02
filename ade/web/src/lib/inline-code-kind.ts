import {
  INLINE_FILE_ICON_BY_EXT,
  INLINE_FILE_ICON_BY_NAME,
  INLINE_FILE_ICONS,
} from './inline-file-icons.generated'
import {
  parseMarkdownFileLink,
  parseMarkdownFolderLink,
} from './markdown-file-link'

/**
 * What an inline-code span in a reply is: a web address (rendered as a
 * link), a file name (rendered with its language mark), a folder, or
 * plain code.
 */
export type InlineCodeKind =
  | { kind: 'url'; href: string }
  | { kind: 'file'; icon: string }
  | { kind: 'folder' }
  | { kind: 'code' }

/** An absolute http(s) address and nothing else (no spaces, no prose). */
const URL_RE = /^https?:\/\/[^\s<>"'`]+$/i
/** A path or file name: no spaces, no call parentheses, no operators. */
const FILE_TOKEN_RE = /^[\w@~.\-/[\]+]+$/
/** `editor.doc`, `view.state.doc`, `rows[0].doc`: a property, however deep. */
const MEMBER_DOC_RE = /^[a-z$_][\w$.[\]]*\.doc$/i
/** `d3.csv`, `spark.read.csv`, `df.write.csv`, `rows[0].csv`: a call. */
const CSV_CALL_RE = /^(?:d3|.*\.(?:read|write)|.*\])\.(?:csv|tsv)$/i
/** `.bashrc`, `.dockerignore`: the ending is the whole name of a real file. */
const DOTFILE_RE =
  /^(?:\w*(?:rc|ignore|profile|env|_?log(?:in|out)|_aliases)|tool-versions|config)$/
/**
 * Extensions that double as member names in code (`console.log`,
 * `res.json`, `event.key`): a mark only when the token is clearly a file.
 */
const AMBIGUOUS_EXT = new Set([
  'log',
  'json',
  'key',
  'data',
  'lock',
  'font',
  'db',
])

/** What a line, range, column or `#L` anchor adds to a path. */
const POSITION_RE = /(?::\d+(?:[-–:]\d+)?|#L\d+(?:[-–]L?\d+)?)$/
/** Extensions that are also the end of a host: `docs.rs:443`, `bun.sh:443`. */
const HOST_ENDINGS = new Set([
  'sh',
  'rs',
  'py',
  'pl',
  'md',
  'ps',
  'mk',
  'cc',
  'mm',
  'ml',
  'so',
  'im',
  'js',
  'db',
])
/** Ports people write behind a host. Any other number is a line. */
const PORTS = new Set([
  443, 3000, 3001, 3306, 5000, 5173, 5432, 6379, 8000, 8080, 8081, 8443, 8888,
  9000, 27017,
])

/**
 * `docs.rs:443`, `example.sh:8080`, `git@host.sh:22`, `ghcr.io/acme/node.js:20`:
 * a host with its port or an image with its tag, not a file at a line.
 */
function isAddress(path: string, position: string): boolean {
  if (!/^:\d+$/.test(position)) return false
  if (/^[^/]+@/.test(path)) return true
  const slash = path.indexOf('/')
  // Nothing before the first slash: an absolute path, never a host.
  if (slash >= 0)
    return /\w\.(?:io|com|net|org|dev|cloud)$/i.test(path.slice(0, slash))
  const ending = path.slice(path.lastIndexOf('.') + 1).toLowerCase()
  return HOST_ENDINGS.has(ending) && PORTS.has(Number(position.slice(1)))
}

/** The Material mark for a file name or path, or null when none fits. */
export function inlineFileIcon(token: string): string | null {
  if (token.length > 200 || !FILE_TOKEN_RE.test(token)) return null
  const slash = token.lastIndexOf('/')
  const base = token.slice(slash + 1).toLowerCase()
  const named = INLINE_FILE_ICON_BY_NAME[base]
  if (named) return named
  if (!base.includes('.')) return null
  // Longest compound extension first: `index.d.ts` before `ts`.
  for (
    let dot = base.indexOf('.');
    dot !== -1;
    dot = base.indexOf('.', dot + 1)
  ) {
    const ext = base.slice(dot + 1)
    const icon = INLINE_FILE_ICON_BY_EXT[ext]
    if (!icon) continue
    if (slash === -1) {
      // `.csv` alone names a kind of file, no file.
      if (dot === 0 && !DOTFILE_RE.test(ext)) return null
      if (MEMBER_DOC_RE.test(base) || CSV_CALL_RE.test(base)) return null
    }
    const stem = base.slice(0, dot)
    if (AMBIGUOUS_EXT.has(ext) && slash === -1 && /^[a-z$][\w$]*$/i.test(stem))
      return null
    return icon
  }
  return null
}

export function inlineCodeKind(text: string): InlineCodeKind {
  const value = text.trim()
  if (value !== text || !value) return { kind: 'code' }
  if (URL_RE.test(value)) return { kind: 'url', href: value }
  if (
    value.length <= 200 &&
    FILE_TOKEN_RE.test(value) &&
    !value.startsWith('@') &&
    inlineFileIcon(value) === null &&
    // `/usr/bin/env` is a program, named without meaning to open it.
    !/\/s?bin\/[^/]+$/.test(value) &&
    parseMarkdownFolderLink(value)
  )
    return { kind: 'folder' }
  // `src/a.ts:47-51` is the file `src/a.ts`.
  const path = value.replace(POSITION_RE, '')
  const position = value.slice(path.length)
  if (position && (!parseMarkdownFileLink(value) || isAddress(path, position)))
    return { kind: 'code' }
  const icon = inlineFileIcon(path)
  return icon ? { kind: 'file', icon } : { kind: 'code' }
}

export function inlineFileIconSvg(icon: string) {
  return INLINE_FILE_ICONS[icon] ?? null
}
