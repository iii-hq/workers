/**
 * An editor the console doesn't know, by the link its person wrote: a name and
 * a template such as `vscode-insiders://file{path}:{line}`. Like the preferred
 * editor it is kept in this browser and the same on every engine, as the
 * program is on this computer. It is checked when it is saved and again every
 * time it is read.
 */

export interface OwnEditor {
  name: string
  template: string
}

export const OWN_EDITOR_KEY = 'iii-own-editor'

const SCHEME = /^([a-z][a-z\d+.-]+):(?=.)/i
const PLACEHOLDER = /\{[^{}]*\}/g
const KNOWN = new Set(['{path}', '{line}', '{host}'])

/** What a browser or a system opens itself: a page, a script, a file, a
 * message, another computer, a system tool. None of them is an editor. */
const NO_EDITOR = new RegExp(
  `^(?:${[
    'javascript|vbscript|applescript|data|blob|file|filesystem|about|resource',
    'view-source|jar|res|mhtml|https?|wss?|ftps?|feed|webcals?|web\\+.*',
    '(?:google)?chrome.*|firefox.*|moz-.*|edge|microsoft.*|ms-.*|opera|brave',
    'x-safari.*|safari.*|mailto|tel|callto|sms|facetime.*|intent|market',
    'ssh|sftp|smb|afp|nfs|vnc|rdp|telnet|ldaps?|shell|search|search-ms',
    'windowsdefender|x-apple.*|x-man-page|terminal|help',
  ].join('|')})$`,
  'i',
)

/** Why `template` can't be used, as a sentence; null when it can. */
export function templateProblem(template: string): string | null {
  if (/[\s\p{Cc}]/u.test(template)) return 'The link can’t have spaces in it.'
  const scheme = SCHEME.exec(template)?.[1]
  if (scheme === undefined)
    return 'The link has to begin with the editor’s own scheme, like myeditor://.'
  if (NO_EDITOR.test(scheme)) return `${scheme}: opens no editor.`
  const used: string[] = template.match(PLACEHOLDER) ?? []
  const strange = used.find((name) => !KNOWN.has(name))
  if (strange) return `${strange} means nothing here.`
  if (/[{}]/.test(template.replace(PLACEHOLDER, '')))
    return 'A { or } stands alone.'
  if (!used.includes('{path}')) return 'The link needs {path}.'
  // The path begins with a slash: its first folder would be the host.
  if (/^[^/]*:\/\{path\}/.test(template))
    return 'Write :// or : in front of {path}, not :/.'
  return null
}

export function parseOwnEditor(
  name: string,
  template: string,
): OwnEditor | null {
  const own = { name: name.trim(), template: template.trim() }
  return own.name !== '' &&
    own.name.length <= 40 &&
    templateProblem(own.template) === null
    ? own
    : null
}

/** Null for none, and for one that was changed into something else. */
export function loadOwnEditor(): OwnEditor | null {
  try {
    const kept: unknown = JSON.parse(
      localStorage.getItem(OWN_EDITOR_KEY) ?? 'null',
    )
    if (!kept || typeof kept !== 'object') return null
    const { name, template } = kept as Record<string, unknown>
    return typeof name === 'string' && typeof template === 'string'
      ? parseOwnEditor(name, template)
      : null
  } catch {
    return null
  }
}

export function saveOwnEditor(own: OwnEditor | null): void {
  try {
    if (own) localStorage.setItem(OWN_EDITOR_KEY, JSON.stringify(own))
    else localStorage.removeItem(OWN_EDITOR_KEY)
  } catch {
    // Storage is blocked or full: it isn't kept.
  }
}

export const reachesOtherMachines = ({ template }: OwnEditor): boolean =>
  template.includes('{host}')

/**
 * The link for one place. `path` is a URL path already, each part of it
 * encoded; behind a `?` or `#` it is one value, and so is encoded whole. A
 * folder has no line (null): `:{line}` goes, or an editor of VS Code's kind
 * would take it for a file.
 */
export function ownEditorUrl(
  { template }: OwnEditor,
  target: { path: string; urlPath: string; line: number | null },
  host: { text: string; remoteAuthority: string },
): string {
  const link =
    target.line === null ? template.replace(/:\{line\}/g, '') : template
  const value = link.search(/[?#]/)
  return link.replace(PLACEHOLDER, (name, at: number) => {
    if (name === '{line}') return String(target.line ?? 1)
    if (name === '{host}')
      return link.slice(0, at).endsWith('ssh-remote+')
        ? host.remoteAuthority
        : host.text
    return value !== -1 && at > value
      ? encodeURIComponent(target.path)
      : target.urlPath
  })
}
