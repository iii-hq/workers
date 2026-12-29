/** What the window offers: the kinds, and the places that have settings of their own. */
import type { ExtensionIii } from '@iii-dev/console-ui'
import type { Kind, Project } from '../live'
import { placeOf } from '../places'
import { type Choice, choices } from './kinds'

export interface Found {
  kinds: Choice[]
  places: { value: string; label: string }[]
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

export async function find(iii: Pick<ExtensionIii, 'call'>): Promise<Found> {
  const { kinds, places } = await iii.call<{ kinds: Kind[]; places: string[] }>('writing::kinds', {}, { timeoutMs: 15_000 })
  // Only for the names of projects, so without a harness their ids stand there.
  const projects = places.some((scope) => scope.startsWith('project:'))
    ? await iii
        .call<{ projects: Project[] }>('harness::projects::list', { version: 2 }, { timeoutMs: 5_000 })
        .then((listed) => listed.projects)
        .catch(() => [])
    : []
  return { kinds: choices(kinds), places: placeLabels(places, projects) }
}
