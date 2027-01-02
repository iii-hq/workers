/** What the window offers: the kinds, and the places that have settings of their own. */
import type { ExtensionIii } from '@iii-dev/console-ui'
import type { Kind, Project } from '../writing/live'
import { placeOf } from '../writing/places'
import { type Choice, choices } from './kinds'

export interface Found {
  kinds: Choice[]
  places: { value: string; label: string }[]
  hasStyle: boolean
  styleByScope: Record<string, boolean>
}

/** Two places can have the same name, and their texts may go to different models. */
export function placeLabels(scopes: readonly string[], projects: readonly Project[]): Found['places'] {
  const label = (scope: string) => {
    const { name, what } = placeOf(scope, projects)
    return `${name} · ${what ?? 'Project'}`
  }
  return scopes.map((scope) => {
    const isTwice = scopes.some((other) => other !== scope && label(other) === label(scope))
    return { value: scope, label: isTwice ? `${label(scope)} (${scope})` : label(scope) }
  })
}

const TIMEOUT = { timeoutMs: 15_000 }

/** Only names and flags. The router's entry has the providers' keys too. */
interface Places {
  scopes: string[]
  has_style: boolean
  scope_has_style: Record<string, boolean>
}

export async function find(iii: Pick<ExtensionIii, 'call'>): Promise<Found> {
  const [{ kinds }, saved] = await Promise.all([
    iii.call<{ kinds: Kind[] }>('router::kinds', {}, TIMEOUT),
    iii.call<Places>('router::writing-places', {}, TIMEOUT),
  ])
  const places = saved.scopes
  // Only for the names of projects, so without a harness their ids stand there.
  const projects = places.some((scope) => scope.startsWith('project:'))
    ? await iii
        .call<{ projects: Project[] }>('harness::projects::list', { version: 2 }, { timeoutMs: 5_000 })
        .then((listed) => listed.projects)
        .catch(() => [])
    : []
  return {
    kinds: choices(kinds),
    places: placeLabels(places, projects),
    hasStyle: saved.has_style,
    styleByScope: saved.scope_has_style,
  }
}
