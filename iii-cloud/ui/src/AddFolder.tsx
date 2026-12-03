// Step 1 of Add a project, the two ways in (canvas Ov14 and Ov15): a folder of this machine that is a git
// repository, or a project iii cloud already has and the folder to work on it in.

import type { Host } from '@iii-dev/console-ui'
import { Button, IconButton, SearchField, Select, Skeleton, TerminalCommandLine } from '@iii-dev/console-ui'
import { RefreshCw } from 'lucide-react'
import { useState } from 'react'
import { AddRow, PathField, Where } from './AddParts'
import { type Listed, type useAccountProjects, useFolders } from './AddProject'
import { plainMessage, plural, tilde } from './model'
import { Mono, Notice, SectionCard, Spinner } from './parts'
import type { Place } from './Start'
import type { Status } from './types'

type Account = ReturnType<typeof useAccountProjects>

/** A project of iii cloud as its row names it: the repository, else its name. */
const label = (p: Listed) => p.repository || p.name

/**
 * What iii cloud and this machine know of a folder, and where it sorts (Ov14 groups them in this order): not on
 * iii cloud yet (0), in iii cloud, a project of a team being built from its repository (1), on this machine
 * already (2), not on GitHub at all (3). Nothing is said about iii cloud while the projects are being read or a
 * team's read failed: that is not "not on iii cloud".
 */
function folderState(f: { path: string; repository: string | null }, places: Place[], account: Account) {
  if (places.some((p) => p.path === f.path)) return { rank: 2, where: <Where kind="machine">On this machine</Where> }
  if (!f.repository) return { rank: 3, where: <Where kind="plain">Not on GitHub</Where> }
  const there = account.projects.find((p) => p.repository === f.repository)
  if (there) return { rank: 1, where: <Where kind="cloud">{`In iii cloud · team ${there.team.name}`}</Where> }
  return {
    rank: 0,
    where: account.loaded && !account.failed.length ? <Where kind="plain">Not on iii cloud yet</Where> : null,
  }
}

/** A folder of this machine (Ov14): the git folders under the path, each with where it stands. */
export function FolderStep({
  host,
  places,
  account,
  reading,
  onPick,
}: {
  host: Host
  places: Place[]
  account: Account
  /** The folder being read (its row waits, the others cannot be picked meanwhile). */
  reading: string | null
  onPick: (path: string) => void
}) {
  // `typed` is what the field says; `listed` the folder the list shows (Enter or Browse sends it there).
  const [typed, setTyped] = useState<string | null>(null)
  const [listed, setListed] = useState('')
  const { data, error, loading, refetch } = useFolders(host, listed)
  const where = typed ?? (data ? `${tilde(data.path)}/` : '')
  const git = (data?.folders.filter((f) => f.git && !f.worktree) ?? [])
    .map((f) => ({ f, ...folderState(f, places, account) }))
    .sort((a, b) => a.rank - b.rank || a.f.name.localeCompare(b.f.name))
  const here = data ? tilde(data.path) : listed || '…'
  return (
    <>
      <div className="iii-cloud-add-labeled">
        <span className="iii-cloud-setup-label">Folder</span>
        <PathField
          host={host}
          label="Folder"
          value={where}
          onChange={setTyped}
          onEnter={(p) => setListed(p.replace(/\/+$/, '') || p)}
        />
      </div>
      {error ? (
        <Notice
          variant="warn"
          headline={plainMessage(error)}
          action={
            <Button size="sm" variant="secondary" onClick={refetch}>
              Try again
            </Button>
          }
        />
      ) : (
        <SectionCard
          title={`Git folders in ${here}`}
          afterTitle={data ? `${git.length} found` : undefined}
          flush
          end={
            <IconButton label="Read the folders again" variant="ghost" onClick={refetch}>
              <RefreshCw />
            </IconButton>
          }
        >
          {loading && !data ? (
            <Skeleton className="iii-cloud-add-skel" />
          ) : git.length ? (
            <ul className="iii-cloud-listrows">
              {git.map(({ f, rank, where: state }) => (
                <AddRow
                  key={f.path}
                  name={f.name}
                  sub={
                    <>
                      <Mono>{tilde(f.path)}</Mono>
                      {f.repository ? ` ${f.repository}${f.branch ? ` · ${f.branch}` : ''}` : ' no GitHub remote'}
                    </>
                  }
                  end={reading === f.path ? <Spinner /> : state}
                  dim={rank === 3}
                  chevron={rank !== 2}
                  busy={!!reading}
                  onPick={f.repository ? () => onPick(f.path) : undefined}
                />
              ))}
            </ul>
          ) : (
            <div className="iii-cloud-add-empty">
              <span>{`No git folders in ${here}.`}</span>
              <span className="iii-cloud-desc">
                Type another path or Browse. If the path above is the project itself, use it as it is.
              </span>
              <span>
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={!data || !!reading}
                  onClick={() => onPick(where.replace(/\/+$/, ''))}
                >
                  {reading ? <Spinner /> : null}
                  {`Use ${where.replace(/\/+$/, '')}`}
                </Button>
              </span>
            </div>
          )}
        </SectionCard>
      )}
      <p className="iii-cloud-add-foot-note">
        Not listed? Type its path above or Browse. A folder needs a GitHub remote: iii cloud builds from GitHub.
      </p>
    </>
  )
}

/** The git command that puts a repository in a folder. */
export const cloneCommand = (repository: string, dir: string) => `git clone https://github.com/${repository} ${dir}`

/** A project in iii cloud (Ov15): the teams' projects, and for one the folder it is worked on in. */
export function CloudStep({
  host,
  status,
  places,
  account,
  reading,
  onUse,
  refusal,
}: {
  host: Host
  status: Status
  places: Place[]
  account: Account
  reading: string | null
  onUse: (project: Listed, dir: string) => void
  /** The worker's refusal of the folder last used, shown in the panel it came from. */
  refusal?: { id: string; node: React.ReactNode } | null
}) {
  const teams = status.connection.teams
  const [team, setTeam] = useState('')
  const [q, setQ] = useState('')
  const [open, setOpen] = useState<string | null>(null)
  const [dir, setDir] = useState('')
  const shown = account.projects.filter(
    (p) => (!team || p.team.id === team) && `${p.name} ${p.repository}`.toLowerCase().includes(q.trim().toLowerCase()),
  )
  const usual = tilde((places[0]?.path ?? '').replace(/\/[^/]*$/, '')) || '~/workspaces'
  const choose = (p: Listed) => {
    setOpen(open === p.id ? null : p.id)
    setDir(`${usual}/${label(p).split('/').pop()}`)
  }
  return (
    <>
      <div className="iii-cloud-add-filters">
        {teams.length > 1 ? (
          <div className="iii-cloud-add-labeled">
            <label className="iii-cloud-setup-label" htmlFor="iii-cloud-add-team">
              Team
            </label>
            <Select
              id="iii-cloud-add-team"
              aria-label="Team"
              value={team}
              options={[{ value: '', label: 'All teams' }, ...teams.map((t) => ({ value: t.id, label: t.name }))]}
              onChange={setTeam}
            />
          </div>
        ) : null}
        <div className="iii-cloud-add-labeled">
          <label className="iii-cloud-setup-label" htmlFor="iii-cloud-add-search">
            Search projects
          </label>
          <SearchField id="iii-cloud-add-search" value={q} onChange={setQ} placeholder="Project or repository" />
        </div>
      </div>
      {account.failed.length ? (
        <Notice
          variant="warn"
          headline={`${account.failed.map((t) => `${t.name}'s`).join(' and ')} projects could not be read`}
          action={
            <Button size="sm" variant="secondary" onClick={account.retry}>
              Try again
            </Button>
          }
        />
      ) : null}
      <SectionCard
        title={account.loaded ? `${plural(shown.length, 'project')} in your teams` : 'Projects in your teams'}
        flush
        end={
          <IconButton label="Read the projects again" variant="ghost" onClick={account.retry}>
            <RefreshCw />
          </IconButton>
        }
      >
        {!account.loaded ? (
          <Skeleton className="iii-cloud-add-skel" />
        ) : shown.length ? (
          <ul className="iii-cloud-listrows">
            {shown.map((p) => {
              const place = places.find((pl) => pl.cp === p.id)
              return (
                <AddRow
                  key={p.id}
                  name={label(p)}
                  sub={[`team ${p.team.name}`, p.environments != null ? plural(p.environments, 'environment') : null]
                    .filter(Boolean)
                    .join(' · ')}
                  end={
                    place ? (
                      <Where kind="machine">
                        On this machine · <Mono>{tilde(place.path)}</Mono>
                      </Where>
                    ) : p.repository ? (
                      <Button size="sm" variant="secondary" aria-expanded={open === p.id} onClick={() => choose(p)}>
                        Choose its folder
                      </Button>
                    ) : (
                      // No repository: the worker refuses every folder for it.
                      <Where kind="plain">No repository</Where>
                    )
                  }
                >
                  {open === p.id ? (
                    <div className="iii-cloud-add-panel">
                      <span className="iii-cloud-add-paneltitle">{`Where is ${label(p)} on this machine?`}</span>
                      <PathField host={host} label={`Folder of ${label(p)}`} value={dir} onChange={setDir}>
                        <Button
                          variant="primary"
                          disabled={!!reading || !dir.trim()}
                          onClick={() => onUse(p, dir.trim())}
                        >
                          {reading ? <Spinner /> : null}
                          Use this folder
                        </Button>
                      </PathField>
                      {refusal?.id === p.id ? refusal.node : null}
                      <span className="iii-cloud-desc">
                        Not cloned yet? Run this in a terminal, then use the folder:
                      </span>
                      <TerminalCommandLine command={cloneCommand(p.repository, dir)} copy />
                    </div>
                  ) : null}
                </AddRow>
              )
            })}
          </ul>
        ) : (
          <div className="iii-cloud-add-empty">
            <span>{account.projects.length ? 'No project matches.' : 'No projects in your teams yet.'}</span>
            <span className="iii-cloud-desc">
              {account.projects.length
                ? 'Try another name, or all teams.'
                : 'Add a folder first: iii cloud creates the project from its repository.'}
            </span>
          </div>
        )}
      </SectionCard>
      <p className="iii-cloud-add-foot-note">
        A project is missing? It is in a team you are not in, or it was deleted.{' '}
        <a href={status.connection.cloud_url} target="_blank" rel="noreferrer">
          Open iii cloud
        </a>
      </p>
    </>
  )
}
