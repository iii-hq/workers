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
 * message, a system tool. None of them is an editor. */
const NO_EDITOR =
  /^(?:javascript|vbscript|data|blob|file|filesystem|about|view-source|https?|wss?|ftps?|mailto|tel|sms|intent|search|search-ms|res|jar|chrome.*|edge|ms-.*)$/i

/** Why `template` can't be used, as a sentence; null when it can. */
export function templateProblem(template: string): string | null {
  if (/[\s\p{Cc}]/u.test(template)) return 'The link can’t have spaces in it.'
  const scheme = SCHEME.exec(template)?.[1]
  if (scheme === undefined)
    return 'The link has to begin with the editor’s own scheme, like myeditor://.'
  if (NO_EDITOR.test(scheme)) return `${scheme}: opens no editor.`
  const used = template.match(PLACEHOLDER) ?? []
  const strange = used.find((name) => !KNOWN.has(name))
  if (strange) return `${strange} means nothing here.`
  if (/[{}]/.test(template.replace(PLACEHOLDER, '')))
    return 'A { or } stands alone.'
  if (!used.includes('{path}')) return 'The link needs {path}.'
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
    // Storage is blocked or full: it is gone with this page.
  }
}

export const reachesOtherMachines = ({ template }: OwnEditor): boolean =>
  template.includes('{host}')

/**
 * The link for one place. `path` is a URL path already, each part of it
 * encoded; behind a `?` or `#` it is one value, and so is encoded whole.
 */
export function ownEditorUrl(
  { template }: OwnEditor,
  target: { path: string; urlPath: string; line: number },
  host: string,
): string {
  const value = template.search(/[?#]/)
  return template.replace(PLACEHOLDER, (name, at: number) => {
    if (name === '{line}') return String(target.line)
    if (name === '{host}') return host
    return value !== -1 && at > value
      ? encodeURIComponent(target.path)
      : target.urlPath
  })
}
