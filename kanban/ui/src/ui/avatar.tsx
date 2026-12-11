import type { AgentProfile } from '../shared'
import { humanize } from './tone'

/** What an assignee reads as: the profile's name, else the id made readable. */
export function assigneeName(id: string | null, agents: readonly AgentProfile[]): string {
  if (!id) return 'Unassigned'
  return agents.find((agent) => agent.id === id)?.name ?? humanize(id)
}

/**
 * An assignee as plain text: the profile's name (else the id made readable),
 * or "Unassigned". People are named, never drawn as initials.
 */
export function AssigneeName({ id, agents }: { id: string | null; agents: readonly AgentProfile[] }) {
  const name = assigneeName(id, agents)
  return (
    <span className="kb-assignee-name" data-empty={id ? undefined : 'true'} title={name}>
      {name}
    </span>
  )
}
