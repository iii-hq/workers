import {
  loadOwnEditor,
  type OwnEditor,
  ownEditorUrl,
  reachesOtherMachines,
} from './own-editor'
import { type SshHost, sshHostText } from './ssh-host'

/**
 * Links that open a file or a folder in an editor on the computer the
 * BROWSER runs on: `vscode://file/...` for its own files, or over SSH for
 * another machine's. There is deliberately no backend involvement: the
 * engine's machine may have no screen at all.
 */

/** `own`: the one its person set up, see `own-editor`. */
export type EditorId = 'cursor' | 'vscode' | 'zed' | 'own'

export interface Editor {
  id: EditorId
  label: string
}

export const EDITORS: readonly Editor[] = [
  { id: 'vscode', label: 'VS Code' },
  { id: 'cursor', label: 'Cursor' },
  { id: 'zed', label: 'Zed' },
]

/** Those to choose from, their person's own last. */
export function editors(): readonly Editor[] {
  const own = loadOwnEditor()
  return own ? [...EDITORS, { id: 'own', label: own.name }] : EDITORS
}

export interface EditorTarget {
  /** Absolute, as the engine's machine names it. */
  path: string
  kind: 'file' | 'folder'
  /** A file's line, from 1. */
  line?: number
}

export function isEditorId(value: unknown): value is EditorId {
  return editors().some((editor) => editor.id === value)
}

export function editorLabel(id: EditorId): string {
  return editors().find((editor) => editor.id === id)?.label ?? id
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
    !path
      .split(/[\\/]/)
      .some((segment) => segment === '.' || segment === '..') &&
    // Half of a character pair, which no URL can hold.
    !/\p{Surrogate}/u.test(path)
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

/**
 * The machine as VS Code's SSH extension names it in a link. VS Code
 * lowercases that part and the extension splits it on "+", so a name with
 * either, or with a port, goes in the extension's own hex form. So does one
 * that starts like that form: a reader takes `{` or a space in hex, and also
 * a digit (`34.120.5.6` starts with a "4"), for the form itself.
 */
function remoteAuthority(ssh: SshHost): string {
  const plain = sshHostText(ssh)
  if (ssh.port === undefined && !/[A-Z+]|^(?:7b|20|09|0a|0d|3\d)/.test(plain)) {
    return encodeURIComponent(plain)
  }
  const json = JSON.stringify({
    hostName: ssh.host,
    user: ssh.user,
    port: ssh.port,
  })
  // `parseSshHost` lets only ASCII through, so every character is two digits.
  return [...json].map((char) => char.charCodeAt(0).toString(16)).join('')
}

function remoteUrl(
  id: Exclude<EditorId, 'own'>,
  target: EditorTarget,
  ssh: SshHost,
): string {
  const path = urlPath(target.path)
  const line = target.kind === 'file' ? positiveLine(target.line) : null
  if (id === 'zed') {
    return `zed://ssh/${sshHostText(ssh)}${path}${line === null ? '' : `:${line}`}`
  }
  // A remote path with no position opens as a folder, even when it is a file.
  const end = target.kind === 'folder' ? '?windowId=_blank' : `:${line ?? 1}:1`
  return `${id}://vscode-remote/ssh-remote+${remoteAuthority(ssh)}${path}${end}`
}

/** The link for `target` on this computer, or on `ssh`'s machine. */
export function editorUrl(
  id: EditorId,
  target: EditorTarget,
  ssh?: SshHost | null,
  /** The person's own editor, when it was only just entered. */
  own: OwnEditor | null = loadOwnEditor(),
): string {
  const path = urlPath(target.path)
  if (id === 'own') {
    if (!own) throw new Error('no editor of your own')
    if (ssh && !reachesOtherMachines(own)) {
      throw new Error(`the link of ${own.name} has no {host}`)
    }
    const line =
      target.kind === 'file' ? (positiveLine(target.line) ?? 1) : null
    return ownEditorUrl(
      own,
      { path: target.path, urlPath: path, line },
      ssh
        ? { text: sshHostText(ssh), remoteAuthority: remoteAuthority(ssh) }
        : { text: 'localhost', remoteAuthority: 'localhost' },
    )
  }
  if (ssh) return remoteUrl(id, target, ssh)
  if (target.kind === 'folder') {
    // Without windowId, VS Code and Cursor put the folder in the window last
    // used, in place of what is open there. A window that already shows the
    // folder comes to the front either way.
    return `${id}://file${path}${id === 'zed' ? '' : '?windowId=_blank'}`
  }
  const line = positiveLine(target.line)
  return `${id}://file${path}${line === null ? '' : `:${line}`}`
}
