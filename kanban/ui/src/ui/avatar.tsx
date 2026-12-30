import type { AgentProfile } from '../shared'
import { humanize } from './tone'

/** What an assignee reads as: the profile's name, else the id made readable. */
export function assigneeName(id: string | null, agents: readonly AgentProfile[]): string {
  if (!id) return 'Unassigned'
  return agents.find((agent) => agent.id === id)?.name ?? humanize(id)
}

/** The person whose agent it is, on a team board: two of them can have a "Tech Lead". Your own need no name. */
export const otherOwner = (owner: string | null | undefined): string | null =>
  owner && owner !== 'user' ? owner : null

/** Who wrote or holds something: "Tech Lead · Ana" for an agent of somebody else's. */
export function signedName(
  id: string | null,
  owner: string | null | undefined,
  agents: readonly AgentProfile[],
): string {
  const other = otherOwner(owner)
  return other && id ? `${assigneeName(id, agents)} · ${assigneeName(other, agents)}` : assigneeName(id, agents)
}

type Row = { value: string; label: string; group?: string }

/** Who a ticket can go to: you, the other people, then agents, each A–Z. No groups on a board without people. */
export function assigneeRows(agents: readonly AgentProfile[]): Row[] {
  const byName = (a: AgentProfile, b: AgentProfile) => a.name.localeCompare(b.name)
  const people = agents.filter((agent) => agent.person && !agent.gone)
  const profiles = agents.filter((agent) => !agent.person).sort(byName)
  if (people.length === 0) return profiles.map((agent) => ({ value: agent.id, label: agent.name }))
  people.sort((a, b) => Number(b.id === 'user') - Number(a.id === 'user') || byName(a, b))
  return [
    ...people.map((agent) => ({ value: agent.id, label: agent.name, group: 'People' })),
    ...profiles.map((agent) => ({ value: agent.id, label: agent.name, group: 'Your agents' })),
  ]
}

/**
 * An assignee as plain text: the profile's name (else the id made readable),
 * or "Unassigned". People are named, never drawn as initials.
 */
export function AssigneeName({
  id,
  owner,
  agents,
}: {
  id: string | null
  owner?: string | null
  agents: readonly AgentProfile[]
}) {
  const name = signedName(id, owner, agents)
  return (
    <span className="kb-assignee-name" data-empty={id ? undefined : 'true'} title={name}>
      {name}
    </span>
  )
}
