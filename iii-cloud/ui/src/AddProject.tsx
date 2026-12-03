// What the Add a project flow reads: the projects of every team the person is in, the folders of this machine
// (`iii-cloud::folders`), and the refusals of a folder (`AGENT_COPY`, `REPOSITORY_MISMATCH`), shown in place.

import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useCloud } from './api'
import { plainMessage, workerError } from './model'
import { Notice } from './parts'
import type { Status, WorkerError } from './types'

/** A project of iii cloud, as the team's list has it. */
export type Listed = {
  id: string
  name: string
  repository: string
  team: { id: string; name: string }
  environments: number | null
}

type Raw = {
  id: string
  name: string
  repository?: { full_name?: string } | null
  environments?: unknown[]
  delete_after?: string | null
  status?: string
}

type Read = { projects: Listed[] | null; error: WorkerError | null }

/** Reads one team's projects (`GET /teams/{id}/projects`, the page's read-only proxy) and hands them up. */
function TeamReader({
  host,
  status,
  team,
  onRead,
  retry,
}: {
  host: Host
  status: Status
  team: { id: string; name: string }
  onRead: (id: string, r: Read) => void
  /** Moves when the person presses "Try again". */
  retry: number
}) {
  const c = useCloud<{ projects: Raw[] }>(host, status, null, `/teams/${team.id}/projects`)
  const again = c.refetch
  useEffect(() => {
    if (retry) again()
  }, [retry])
  useEffect(() => {
    const projects = c.data
      ? c.data.projects
          .filter((p) => !p.delete_after && p.status !== 'deleting' && p.status !== 'deleted')
          .map((p) => ({
            id: p.id,
            name: p.name,
            repository: p.repository?.full_name ?? '',
            team,
            environments: Array.isArray(p.environments) ? p.environments.length : null,
          }))
      : null
    onRead(team.id, { projects, error: c.error })
  }, [c.data, c.error, team, onRead])
  return null
}

/** The projects of every team the person is in; a team whose read failed is in `failed`, never counted as empty. */
export function useAccountProjects(status: Status) {
  const [reads, setReads] = useState<Record<string, Read>>({})
  const [retry, setRetry] = useState(0)
  const teams = status.connection.teams
  const onRead = useCallback((id: string, r: Read) => setReads((o) => ({ ...o, [id]: r })), [])
  const answered = (id: string) => !!(reads[id]?.projects || reads[id]?.error)
  const loaded = teams.every((t) => answered(t.id))
  const projects = teams.flatMap((t) => reads[t.id]?.projects ?? [])
  const failed = teams.filter((t) => !reads[t.id]?.projects && reads[t.id]?.error)
  const readers = (host: Host) =>
    teams.map((t) => <TeamReader key={t.id} host={host} status={status} team={t} onRead={onRead} retry={retry} />)
  return {
    projects,
    loaded,
    failed,
    error: failed.length ? (reads[failed[0].id]?.error ?? null) : null,
    teams: teams.length,
    retry: () => setRetry(retry + 1),
    readers,
  }
}

/** What went wrong reading the projects, as a notice with "Try again" (null when every team answered). */
export function ReadFailure({
  failed,
  teams,
  error,
  retry,
}: {
  failed: { name: string }[]
  teams: number
  error: WorkerError | null
  retry: () => void
}) {
  if (!failed.length || !error) return null
  const who = teams > 1 ? failed.map((t) => `${t.name}'s`).join(' and ') : "iii cloud's"
  return (
    <Notice
      variant="warn"
      headline={`${who} projects could not be read`}
      detail={plainMessage(error)}
      action={
        <Button size="sm" variant="secondary" onClick={retry}>
          Try again
        </Button>
      }
    />
  )
}

/** What the worker's `AGENT_COPY` and `REPOSITORY_MISMATCH` refusals say, in place, with the way on. */
export function Refusal({ error, onPath }: { error: WorkerError; onPath: (dir: string) => void }) {
  const main = error.code === 'AGENT_COPY' ? error.fix : null
  return (
    <Notice
      variant="warn"
      headline={plainMessage(error)}
      action={
        main ? (
          <Button size="sm" variant="secondary" onClick={() => onPath(main)}>
            Use {main}
          </Button>
        ) : undefined
      }
    />
  )
}

/** One folder `iii-cloud::folders` lists: `repository` is "owner/repo" only when its origin is on GitHub. */
export type FolderEntry = {
  name: string
  path: string
  git: boolean
  repository: string | null
  branch: string | null
  /** A linked worktree (its `.git` is a file), like the agent's copies: never listed as a project folder. */
  worktree?: boolean
}

/** The answer of `iii-cloud::folders`: the folder read (absolute), its parent (null at home) and its folders. */
export type Folders = { path: string; parent: string | null; folders: FolderEntry[] }

/**
 * The folders under `path` (absolute or `~/…`; none: the worker's default), read again when the path changes
 * and on `refetch`. An answer to an older request is dropped.
 */
export function useFolders(host: Host, path: string | null) {
  const [state, setState] = useState<{ key: string | null; data: Folders | null; error: WorkerError | null }>({
    key: null,
    data: null,
    error: null,
  })
  const [tick, setTick] = useState(0)
  const seq = useRef(0)
  const key = path === null ? null : `${path}#${tick}`
  useEffect(() => {
    const mine = ++seq.current
    if (key === null) return
    host.iii
      .call<Folders>('iii-cloud::folders', path ? { path } : {}, { timeoutMs: 30_000 })
      .then(
        // A worker too old to answer lists nothing.
        (data) => ({
          data: { ...data, path: data?.path ?? '', parent: data?.parent ?? null, folders: data?.folders ?? [] },
          error: null,
        }),
        (err) => ({ data: null, error: workerError(err, errorCode(err), errorMessage(err)) }),
      )
      .then((r) => {
        if (mine === seq.current) setState({ key, ...r })
      })
  }, [host, key])
  const fresh = state.key === key
  return {
    data: fresh ? state.data : null,
    error: fresh ? state.error : null,
    loading: key !== null && !fresh,
    refetch: () => setTick((t) => t + 1),
  }
}
