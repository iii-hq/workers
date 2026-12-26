/** Which projects of iii cloud a project of the machine is linked to, and which it could be. Free of React. */

import type { ProjectCloud } from './types'

/** iii cloud links one project of the machine to at most this many (`cloud_links`). */
export const LINKS_MAX = 10

/** A project of the person's teams in iii cloud. */
export interface CloudChoice {
  id: string
  name: string
  team: { id: string; name: string; slug: string }
  /** `owner/name`; null when its code comes from a CI. */
  repository: string | null
}

export interface LinkRow {
  id: string
  name: string
  /** How it came to be linked. */
  how: string
}

const HOW: Record<string, string> = { chosen: 'Chosen by you', used: 'Used on this machine', repository: 'Same repository' }

/**
 * What is linked, with what the person has just changed: iii cloud is read
 * again a moment after a link is added, and the row doesn't wait for it.
 */
export function linkRows(cloud: ProjectCloud | null | undefined, added: readonly CloudChoice[], removed: ReadonlySet<string>): LinkRow[] {
  const known = (cloud?.projects ?? []).map((p) => ({ id: p.id, name: p.name, how: HOW[p.how] ?? 'Linked' }))
  const fresh = added.filter((a) => !known.some((k) => k.id === a.id)).map((a) => ({ id: a.id, name: a.name, how: 'Chosen by you' }))
  return [...fresh, ...known].filter((r) => !removed.has(r.id))
}

export interface ChoiceGroup {
  label: string
  options: { value: string; label: string; description: string; keywords: string[] }[]
}

/** What can be added, by team: what isn't linked yet. */
export function choiceGroups(all: readonly CloudChoice[], linked: readonly LinkRow[]): ChoiceGroup[] {
  const groups = new Map<string, ChoiceGroup>()
  for (const c of all) {
    if (linked.some((l) => l.id === c.id)) continue
    const group = groups.get(c.team.id) ?? { label: c.team.name, options: [] }
    group.options.push({ value: c.id, label: c.name, description: c.repository ?? 'Sent by your CI', keywords: [c.name, c.repository ?? '', c.team.name] })
    groups.set(c.team.id, group)
  }
  return [...groups.values()]
}
