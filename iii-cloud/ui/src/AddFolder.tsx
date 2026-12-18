// Step 1 of Add a project, the two ways in (canvas Ov14 and Ov15): a folder of this machine that is a git
// repository, or a project iii cloud already has and the folder to work on it in.

import type { Host } from '@iii-dev/console-ui'
import { Button, EmptyState, IconButton, SearchField, Select, Skeleton, TerminalCommandLine } from '@iii-dev/console-ui'
import { RefreshCw } from '@iii-workers/icons'
import { useState } from 'react'
import { AddRow, PathField, Where } from './AddParts'
import { type Listed, ReadFailure, type useAccountProjects, useFolders } from './AddProject'
import * as cl from './cloud'
import { plainMessage, plural, tilde } from './model'
import { Notice, PathMono, Spinner } from './parts'
import type { Place } from './Start'
import type { Status } from './types'

type Account = ReturnType<typeof useAccountProjects>

/** The Team filter's default: a value of its own, so the Select shows "All teams" as chosen. */
const ALL = 'all'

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
  initial = '',
  narrow = false,
}: {
  host: Host
  places: Place[]
  account: Account
  /** The folder being read (its row waits, the others cannot be picked meanwhile). */
  reading: string | null
  onPick: (path: string) => void
  /** The path the field starts with (a folder that could not be read stays in it). */
  initial?: string
  /** A phone: the title names the folder's last segment, so it is never cut at its end. */
  narrow?: boolean
}) {
  // `typed` is what the field says; `listed` the folder the list shows (Enter or Browse sends it there).
  const [typed, setTyped] = useState<string | null>(initial ? tilde(initial) : null)
  const [listed, setListed] = useState('')
  const { data, error, loading, refetch } = useFolders(host, listed)
  const where = typed ?? (data ? `${tilde(data.path)}/` : '')
  const inside = data?.folders.filter((f) => f.git && !f.worktree) ?? []
  // Browse opened AT a repository: it lists no git folders inside, so its parent says what the folder itself is.
  const up = useFolders(host, data && !inside.length ? data.parent : null)
  const itself = up.data?.folders.find((f) => f.path === data?.path && f.git && !f.worktree)
  const git = (inside.length ? inside : itself ? [itself] : [])
    .map((f) => ({ f, ...folderState(f, places, account) }))
    .sort((a, b) => a.rank - b.rank || a.f.name.localeCompare(b.f.name))
  const here = data ? tilde(data.path) : listed || '…'
  const shown = narrow && here.split('/').length > 2 ? `…/${here.split('/').pop()}` : here
  // The worker's refusal of a path that is not there carries the OS error; the page says it plainly.
  const missing = error && /no such file|not a directory|\bENOENT\b/i.test(error.message)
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
          onUse={onPick}
        />
      </div>
      {error ? (
        <Notice
          variant="warn"
          headline={
            missing
              ? `There is no folder at ${here}. Check the path, or pick the folder with Browse.`
              : plainMessage(error)
          }
          action={
            <Button size="sm" variant="secondary" onClick={refetch}>
              Try again
            </Button>
          }
        />
      ) : (
        <cl.Panel
          title={`Git folders in ${shown}`}
          aria-label={`Git folders in ${shown}`}
          role="region"
          after={data ? `${git.length} found` : undefined}
          flush
          end={
            <IconButton label="Read the folders again" variant="ghost" onClick={refetch}>
              <RefreshCw />
            </IconButton>
          }
        >
          {(loading && !data) || (data && !inside.length && up.loading) ? (
            <Skeleton className="iii-cloud-add-skel" />
          ) : git.length ? (
            <ul className="iii-cloud-listrows">
              {git.map(({ f, rank, where: state }) => (
                <AddRow
                  key={f.path}
                  name={f.name}
                  sub={
                    <>
                      <PathMono path={tilde(f.path)} />
                      <span className="iii-cloud-add-repo">
                        {f.repository ? `${f.repository}${f.branch ? ` · ${f.branch}` : ''}` : 'needs a GitHub remote'}
                      </span>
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
            <EmptyState
              compact
              className="iii-cloud-add-empty"
              title={`No git folders in ${here}.`}
              description="Type another path or Browse. If the path above is the project itself, use it as it is."
              action={
                data && !reading
                  ? {
                      label: `Use ${where.replace(/\/+$/, '') || '/'}`,
                      onClick: () => onPick(where.replace(/\/+$/, '') || '/'),
                    }
                  : undefined
              }
            />
          )}
        </cl.Panel>
      )}
      <p className="iii-cloud-add-foot-note">
        Not listed? Type its path above and press Enter, or Browse. A folder needs a GitHub remote: iii cloud builds
        from GitHub.
      </p>
    </>
  )
}

/** The git command that puts a repository in a folder. */
export const cloneCommand = (repository: string, dir: string) =>
  `git clone https://github.com/${repository} ${shellPath(dir)}`
/** A path as a shell reads it: quoted when it has a space or another special character, `~/` kept outside the quotes. */
const shellPath = (dir: string) => {
  if (/^[\w@%+=:,./~-]*$/.test(dir)) return dir
  const home = dir.startsWith('~/') ? '~/' : ''
  return `${home}'${dir.slice(home.length).replace(/'/g, "'\\''")}'`
}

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
  const [team, setTeam] = useState(ALL)
  const [q, setQ] = useState('')
  const [open, setOpen] = useState<string | null>(null)
  const [dir, setDir] = useState('')
  // The ones to choose first, then those already on this machine (Ov15), by name inside each; one without a repository last.
  const rank = (p: Listed) => (places.some((pl) => pl.cp === p.id) ? 1 : p.repository ? 0 : 2)
  const shown = account.projects
    .filter(
      (p) =>
        (team === ALL || p.team.id === team) &&
        `${p.name} ${p.repository}`.toLowerCase().includes(q.trim().toLowerCase()),
    )
    .sort((a, b) => rank(a) - rank(b) || label(a).localeCompare(label(b)))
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
              options={[{ value: ALL, label: 'All teams' }, ...teams.map((t) => ({ value: t.id, label: t.name }))]}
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
      <ReadFailure failed={account.failed} teams={teams.length} error={account.error} retry={account.retry} />
      <cl.Panel
        title={
          account.loaded ? `${plural(account.projects.length, 'project')} in your teams` : 'Projects in your teams'
        }
        aria-label={
          account.loaded ? `${plural(account.projects.length, 'project')} in your teams` : 'Projects in your teams'
        }
        role="region"
        after={account.loaded && (q.trim() || team !== ALL) ? `${shown.length} found` : undefined}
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
                        On this machine · <PathMono path={tilde(place.path)} />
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
          <EmptyState
            compact
            title={account.projects.length ? 'No project matches.' : 'No projects in your teams yet.'}
            description={
              account.projects.length
                ? teams.length > 1
                  ? 'Try another name, or all teams.'
                  : 'Try another name.'
                : 'Add a folder first: iii cloud creates the project from its repository.'
            }
          />
        )}
      </cl.Panel>
      <p className="iii-cloud-add-foot-note">
        A project is missing? It is in a team you are not in, or it was deleted.{' '}
        <a href={status.connection.cloud_url} target="_blank" rel="noreferrer">
          Open iii cloud
        </a>
      </p>
    </>
  )
}
