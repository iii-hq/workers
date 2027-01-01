/* File-name driven facts every pane agrees on: which Monaco language a
   path gets, and which paths are shown from their bytes: pictures,
   sound, video, fonts and documents. React-free so loaders and
   tests can import it without the editor. */

/** File-extension → Monaco language id (unknown ids render plain). */
export function monacoLangFromPath(path: string): string {
  const lower = path.toLowerCase()
  if (lower.endsWith('dockerfile')) return 'dockerfile'
  if (lower.endsWith('makefile')) return 'shell'
  const ext = lower.match(/\.([a-z0-9]+)$/)?.[1]
  switch (ext) {
    case 'ts':
    case 'tsx':
    case 'mts':
    case 'cts':
      return 'typescript'
    case 'js':
    case 'jsx':
    case 'mjs':
    case 'cjs':
      return 'javascript'
    case 'json':
    case 'jsonc':
    case 'ipynb':
      return 'json'
    case 'yml':
    case 'yaml':
      return 'yaml'
    case 'md':
    case 'mdx':
      return 'markdown'
    case 'rs':
      return 'rust'
    case 'go':
      return 'go'
    case 'py':
    case 'pyi':
      return 'python'
    case 'rb':
      return 'ruby'
    case 'sh':
    case 'bash':
    case 'zsh':
      return 'shell'
    case 'html':
    case 'htm':
      return 'html'
    case 'css':
      return 'css'
    case 'scss':
      return 'scss'
    case 'less':
      return 'less'
    case 'sql':
      return 'sql'
    case 'xml':
    case 'svg':
      return 'xml'
    case 'toml':
    case 'ini':
      return 'ini'
    case 'java':
      return 'java'
    case 'kt':
    case 'kts':
      return 'kotlin'
    case 'swift':
      return 'swift'
    case 'c':
    case 'h':
      return 'c'
    case 'cpp':
    case 'cc':
    case 'hpp':
      return 'cpp'
    case 'cs':
      return 'csharp'
    case 'php':
      return 'php'
    case 'graphql':
    case 'gql':
      return 'graphql'
    default:
      return 'plaintext'
  }
}

/** Extension → MIME for the image preview (SVG stays in the text editor
    — it's editable markup first). */
export function imageMimeFromPath(path: string): string | null {
  const ext = path.toLowerCase().match(/\.([a-z0-9]+)$/)?.[1]
  switch (ext) {
    case 'png':
      return 'image/png'
    case 'jpg':
    case 'jpeg':
      return 'image/jpeg'
    case 'gif':
      return 'image/gif'
    case 'webp':
      return 'image/webp'
    case 'bmp':
      return 'image/bmp'
    case 'ico':
      return 'image/x-icon'
    case 'avif':
      return 'image/avif'
    default:
      return null
  }
}

export type BinaryKind = 'image' | 'audio' | 'video' | 'font' | 'document' | 'pdf'

/* What browsers play or draw by themselves. Left out on purpose: `.ts` and
   `.mts` are TypeScript here, and a playlist only names files elsewhere. */
const MEDIA_FILES = new Map<string, { kind: BinaryKind; mime: string }>([
  ['mp3', { kind: 'audio', mime: 'audio/mpeg' }],
  ['wav', { kind: 'audio', mime: 'audio/wav' }],
  ['ogg', { kind: 'audio', mime: 'audio/ogg' }],
  ['oga', { kind: 'audio', mime: 'audio/ogg' }],
  ['opus', { kind: 'audio', mime: 'audio/ogg' }],
  ['m4a', { kind: 'audio', mime: 'audio/mp4' }],
  ['aac', { kind: 'audio', mime: 'audio/aac' }],
  ['flac', { kind: 'audio', mime: 'audio/flac' }],
  ['weba', { kind: 'audio', mime: 'audio/webm' }],
  ['aif', { kind: 'audio', mime: 'audio/aiff' }],
  ['aiff', { kind: 'audio', mime: 'audio/aiff' }],
  ['mp4', { kind: 'video', mime: 'video/mp4' }],
  ['m4v', { kind: 'video', mime: 'video/mp4' }],
  ['webm', { kind: 'video', mime: 'video/webm' }],
  ['ogv', { kind: 'video', mime: 'video/ogg' }],
  ['mov', { kind: 'video', mime: 'video/quicktime' }],
  ['mkv', { kind: 'video', mime: 'video/x-matroska' }],
  ['pdf', { kind: 'pdf', mime: 'application/pdf' }],
  ['ttf', { kind: 'font', mime: 'font/ttf' }],
  ['otf', { kind: 'font', mime: 'font/otf' }],
  ['woff', { kind: 'font', mime: 'font/woff' }],
  ['woff2', { kind: 'font', mime: 'font/woff2' }],
])

/** What the `document` worker turns into text, without what is text already
    (CSV has a table of its own, RTF its preview) and PDF. */
const DOCUMENT = /\.(?:doc|docx|docm|ppt|pps|pptx|pptm|ppsx|ppsm|xls|xlsx|xlsm|xlsb|odt|ods|odp|epub)$/i

/** The files the editor shows from their bytes instead of as text. */
export function binaryFileOf(path: string): { kind: BinaryKind; mime: string } | null {
  const image = imageMimeFromPath(path)
  if (image !== null) return { kind: 'image', mime: image }
  if (DOCUMENT.test(path)) return { kind: 'document', mime: 'application/octet-stream' }
  return MEDIA_FILES.get(path.toLowerCase().match(/\.([a-z0-9]+)$/)?.[1] ?? '') ?? null
}

export function isMarkdownPath(path: string): boolean {
  return /\.(?:md|markdown)$/i.test(path)
}
