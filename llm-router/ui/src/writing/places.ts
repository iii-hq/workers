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

/** `owner/name` out of what somebody pastes for a repository: its web address,
    or the one `git clone` takes. A login in it is not kept. */
function repository(text: string): string | null {
  const path = text
    .replace(/^[a-z]+:\/\/[^/]*\//i, '')
    .replace(/^[^/\s]+@[^/:]+:/, '')
    .replace(/\/+$/, '')
    .replace(/\.git$/, '')
  return /^[\w.~-]+(?:\/[\w.~-]+)+$/.test(path) ? path : null
}

/** The scope for what the person typed, or `null` when it can't be one. */
export function scopeFor(kind: PlaceKind, typed: string): string | null {
  const text = typed.trim()
  // Callers send a repository in small letters: hosts don't tell `Ada/App` from `ada/app`.
  const name = kind === 'repo' ? (repository(text)?.toLowerCase() ?? null) : text
  return name && name.length <= 200 ? `${kind}:${name}` : null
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
