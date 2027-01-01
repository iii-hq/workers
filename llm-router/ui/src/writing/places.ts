/** The places that can have settings of their own, by the names callers send as `scope`. */
import type { Project } from './live'

export type PlaceKind = 'repo' | 'channel' | 'account'

export const PLACE_KINDS: { value: PlaceKind; label: string; example: string }[] = [
  { value: 'repo', label: 'Repository', example: 'owner/name' },
  { value: 'channel', label: 'Channel', example: '#design' },
  { value: 'account', label: 'Account', example: 'you@example.com' },
]

/** The name callers send for a chat project. */
export const scopeOf = (project: Project) => `project:${project.id}`

/** The host and the path of an address: with `https://` or the like, as `git@host:path`,
    or a well-known host typed without anything before it. */
const ADDRESSES = [
  /^[a-z]+:\/\/(?:[^/]*@)?([^/:@]+)(?::\d*)?\/(.*)$/i,
  /^[^/\s]+@([^/:]+):(.*)$/,
  /^((?:www\.)?(?:git|bitbucket\.|codeberg\.)[\w.-]*\.[a-z]{2,})\/(.*)$/i,
]

/** Hosts whose repositories are always `owner/name`. What follows is a page, such as `pull/12`. */
const TWO_PARTS = /^(?:www\.)?(?:github\.|bitbucket\.org$|codeberg\.org$)/i

/** `owner/name` out of what somebody pastes for a repository: its web address,
    one of its pages, or the address `git clone` takes. A login in it is not kept. */
function repository(text: string): string | null {
  const address = text.replace(/[?#].*$/, '')
  const [, host = '', rest = address] = ADDRESSES.map((form) => form.exec(address)).find(Boolean) ?? []
  // GitLab has groups in groups, and `/-/` before its pages.
  const parts = rest.split('/-/')[0].replace(/\/+$/, '').split('/')
  const path = (TWO_PARTS.test(host) ? parts.slice(0, 2) : parts).join('/').replace(/\.git$/, '')
  return /^[\w.~-]+(?:\/[\w.~-]+)+$/.test(path) ? path : null
}

/** The scope for what the person typed, or `null` when it can't be one. */
export function scopeFor(kind: PlaceKind, typed: string): string | null {
  const text = typed.trim()
  // The router finds a repository in any case, since hosts don't tell `Ada/App` from `ada/app`.
  // `ide`'s page asks in small letters, older ones as the host writes it.
  const name = kind === 'repo' ? (repository(text)?.toLowerCase() ?? null) : text
  return name && name.length <= 200 ? `${kind}:${name}` : null
}

/** The spelling a repository is saved under already, so that it doesn't get a second card. */
export function asSaved(scope: string, saved: readonly string[]): string {
  const isSame = (other: string) => other.startsWith('repo:') && other.toLowerCase() === scope.toLowerCase()
  return saved.includes(scope) ? scope : (saved.find(isSame) ?? scope)
}

export interface Place {
  scope: string
  name: string
  /** What it is, for a place that is no project. */
  what: string | null
}

/** A place in the person's words. One this page doesn't know keeps the name it was saved with. */
export function placeOf(scope: string, projects: readonly Project[] = []): Place {
  const project = projects.find((one) => scopeOf(one) === scope)
  if (project) return { scope, name: project.name, what: null }
  const known = PLACE_KINDS.find(({ value }) => scope.startsWith(`${value}:`))
  if (!known)
    return { scope, name: scope, what: scope.startsWith('project:') ? 'A project that is gone' : 'Another place' }
  return { scope, name: scope.slice(known.value.length + 1), what: known.label }
}
