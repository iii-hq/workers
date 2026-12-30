import {
  INLINE_FILE_ICON_BY_EXT,
  INLINE_FILE_ICON_BY_NAME,
  INLINE_FILE_ICONS,
} from './inline-file-icons.generated'

/**
 * What an inline-code span in a reply is: a web address (rendered as a
 * link), a file name (rendered with its language mark), or plain code.
 */
export type InlineCodeKind =
  | { kind: 'url'; href: string }
  | { kind: 'file'; icon: string }
  | { kind: 'code' }

/** An absolute http(s) address and nothing else (no spaces, no prose). */
const URL_RE = /^https?:\/\/[^\s<>"'`]+$/i
/** A path or file name: no spaces, no call parentheses, no operators. */
const FILE_TOKEN_RE = /^[\w@~.\-/[\]+]+$/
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
  'props',
  'config',
  'settings',
  'option',
  'project',
  'menu',
  'raw',
  'clip',
])

/** A language as people write it after a fence, and the ending of its files. */
const LANGUAGE_ENDINGS: Record<string, string> = {
  bash: 'sh',
  console: 'sh',
  csharp: 'cs',
  dockerfile: 'dockerfile',
  elixir: 'ex',
  haskell: 'hs',
  javascript: 'js',
  kotlin: 'kt',
  markdown: 'md',
  powershell: 'ps1',
  python: 'py',
  ruby: 'rb',
  rust: 'rs',
  shell: 'sh',
  terminal: 'sh',
  typescript: 'ts',
  yaml: 'yml',
  zsh: 'sh',
}

/** The Material mark for a fence's language, or null when it has none. */
export function languageIcon(language: string): string | null {
  const name = language.toLowerCase()
  const ending = Object.hasOwn(LANGUAGE_ENDINGS, name)
    ? LANGUAGE_ENDINGS[name]
    : name
  if (Object.hasOwn(INLINE_FILE_ICON_BY_EXT, ending))
    return INLINE_FILE_ICON_BY_EXT[ending]
  return Object.hasOwn(INLINE_FILE_ICON_BY_NAME, ending)
    ? INLINE_FILE_ICON_BY_NAME[ending]
    : null
}

/** The Material mark for a file name or path, or null when none fits. */
export function inlineFileIcon(token: string): string | null {
  if (token.length > 200 || !FILE_TOKEN_RE.test(token)) return null
  const slash = token.lastIndexOf('/')
  const base = token.slice(slash + 1).toLowerCase()
  if (Object.hasOwn(INLINE_FILE_ICON_BY_NAME, base))
    return INLINE_FILE_ICON_BY_NAME[base]
  if (!base.includes('.')) return null
  // Longest compound extension first: `index.d.ts` before `ts`.
  for (
    let dot = base.indexOf('.');
    dot !== -1;
    dot = base.indexOf('.', dot + 1)
  ) {
    const ext = base.slice(dot + 1)
    if (!Object.hasOwn(INLINE_FILE_ICON_BY_EXT, ext)) continue
    const icon = INLINE_FILE_ICON_BY_EXT[ext]
    const stem = base.slice(0, dot)
    if (AMBIGUOUS_EXT.has(ext) && slash === -1 && /^[a-z$][\w$]*$/i.test(stem))
      return null
    return icon
  }
  return null
}

/** Whether files are called just that, whatever folder they are in:
 *  `Dockerfile`, `Makefile`. */
export function isKnownName(path: string): boolean {
  const base = path.slice(path.lastIndexOf('/') + 1).toLowerCase()
  return Object.hasOwn(INLINE_FILE_ICON_BY_NAME, base)
}

export function inlineCodeKind(text: string): InlineCodeKind {
  const value = text.trim()
  if (value !== text || !value) return { kind: 'code' }
  if (URL_RE.test(value)) return { kind: 'url', href: value }
  const icon = inlineFileIcon(value)
  return icon ? { kind: 'file', icon } : { kind: 'code' }
}

export function inlineFileIconSvg(icon: string) {
  return INLINE_FILE_ICONS[icon] ?? null
}
