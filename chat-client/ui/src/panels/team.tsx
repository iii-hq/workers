import { useEffect, useState } from 'react'
import { THIS_ENGINE } from '../api'
import { Group, Invites, TeamLink } from '../invites'
import { useScreen } from '../screen'
import { at, type TeamList, teamLink } from '../team'
import { Panel } from './panel'
import { PersonRow } from './people'

export function Team({ onClose }: { onClose: () => void }) {
  const { model, status, people, me, openPerson } = useScreen()
  const here = status.team?.id === THIS_ENGINE
  const active = people.filter((p) => p.active)
  const invites = here || me?.admin
  const server = here ? null : (status.team?.id ?? null)
  const [team, setTeam] = useState<TeamList | null>(null)
  useEffect(() => {
    if (invites) return
    let stale = false
    model.identity<TeamList>('team::get', at(server)).then(
      (t) => !stale && setTeam(t),
      // Only the link comes from it.
      () => {},
    )
    return () => {
      stale = true
    }
  }, [model, server, invites])
  return (
    <Panel about={status.team?.host ? `${status.team.host}'s team` : undefined} onClose={onClose} title="People">
      {invites ? <Invites changed={active.length} model={model} server={server} /> : <TeamLink team={team} />}
      <Group title={`${active.length} ${active.length === 1 ? 'person' : 'people'}`}>
        <ul className="tc-people">
          {active.map((p) => (
            <li key={p.name}>
              <PersonRow onOpen={() => openPerson(p.name)} person={p} />
            </li>
          ))}
        </ul>
        {invites || teamLink(team) ? null : (
          <p className="tc-panel__faint">An admin of the team can invite more people.</p>
        )}
      </Group>
    </Panel>
  )
}
