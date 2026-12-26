/**
 * Links that open a file or a folder in an editor on the computer the
 * BROWSER runs on (`vscode://file/...`). There is deliberately no backend
 * involvement: the engine's machine may have no screen at all.
 */

export type EditorId = 'cursor' | 'vscode' | 'zed'

export interface Editor {
  id: EditorId
  label: string
}

export const EDITORS: readonly Editor[] = [
  { id: 'vscode', label: 'VS Code' },
  { id: 'cursor', label: 'Cursor' },
  { id: 'zed', label: 'Zed' },
]

export interface EditorTarget {
  /** Absolute, as the engine's machine names it. */
  path: string
  kind: 'file' | 'folder'
  /** A file's line, from 1. */
  line?: number
}

export function isEditorId(value: unknown): value is EditorId {
  return EDITORS.some((editor) => editor.id === value)
}

export function editorLabel(id: EditorId): string {
  return EDITORS.find((editor) => editor.id === id)?.label ?? id
}

/**
 * Whether a link can name `path`: absolute, and nothing in it that a URL
 * parser or a file system reads as another place. A `..` would drop the
 * segment before it, and over SSH that is the host; a second slash in front
 * is a network share on Windows.
 */
export function isOpenablePath(path: string): boolean {
  return (
    /^(\/(?![\\/])|[A-Za-z]:[\\/])/.test(path) &&
    !path.split(/[\\/]/).some((segment) => segment === '.' || segment === '..')
  )
}

/** `path` as a URL path; every link gets it from here. encodeURI leaves `#`
 * and `?` raw, legal in file names, so each segment is encoded and only the
 * slashes stay. */
function urlPath(path: string): string {
  if (!isOpenablePath(path)) throw new Error(`no editor link for ${path}`)
  const windows = /^[A-Za-z]:[\\/]/.test(path)
  const rooted = windows ? `/${path.replaceAll('\\', '/')}` : path
  return rooted.split('/').map(encodeURIComponent).join('/')
}

function positiveLine(line: number | undefined): number | null {
  return line !== undefined && Number.isInteger(line) && line > 0 ? line : null
}

export function editorUrl(id: EditorId, target: EditorTarget): string {
  const path = urlPath(target.path)
  if (target.kind === 'folder') {
    // Without windowId, VS Code and Cursor put the folder in the window last
    // used, in place of what is open there. A window that already shows the
    // folder comes to the front either way.
    return `${id}://file${path}${id === 'zed' ? '' : '?windowId=_blank'}`
  }
  const line = positiveLine(target.line)
  return `${id}://file${path}${line === null ? '' : `:${line}`}`
}
