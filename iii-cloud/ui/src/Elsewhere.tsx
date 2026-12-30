import type { Host } from '@iii-dev/console-ui'
import { EmptyState, Skeleton } from '@iii-dev/console-ui'
import { useEffect, useState } from 'react'
import { cloudRead } from './api'
import { hubOf, useLocked } from './hub'
import { ErrorPanel, Spinner, useSwitch } from './parts'
import type { Route } from './route'
import { openPayload, placesOf } from './Start'
import type { Status } from './types'

/** A project on this machine that holds an environment: a recent one, or another cloud project of this folder. */
function holderOf(s: Status, envId: string) {
  const p = s.project
  const r = s.recent_projects?.find((x) => x.environment_id === envId)
  if (r) {
    return {
      key: `${r.path}:${r.cloud_project_id}`,
      name: r.cloud_project_name || r.repository,
      env: r.environment_name ?? 'That environment',
      payload: {
        path: r.path,
        cloud_project_id: r.cloud_project_id,
        environment_id: envId,
        mode: r.mode ?? 'worktree',
      },
    }
  }
  for (const c of p?.cloud_projects ?? []) {
    const e = c.environments?.find((x) => x.id === envId && !x.deleted)
    if (p && e && !c.deleted) {
      return {
        key: `${p.path}:${c.id}`,
        name: c.name,
        env: e.name,
        payload: { path: p.path, cloud_project_id: c.id, environment_id: envId, mode: p.workspace?.mode ?? 'worktree' },
      }
    }
  }
  return null
}

type Found = { name: string; project_id?: string; status?: string; delete_after?: string | null }
/** What iii cloud says of an environment that nothing here places: `null` when none of the person's teams has it. */
type Said = { of: string; found?: Found | null; failed?: boolean }

/** Asks each team, again at every refresh: nothing is said to be gone that iii cloud was not asked about. */
function useAsked(host: Host, status: Status, envId: string | null): [Said | null, () => void] {
  const [said, setSaid] = useState<Said | null>(null)
  const [tick, setTick] = useState(0)
  const teams = status.connection.api_key
    ? [status.connection.api_key.team_id]
    : status.connection.teams.map((t) => t.id)
  useEffect(() => {
    if (!envId) return
    let on = true
    const read = async (team: string): Promise<Found | null | 'failed'> => {
      try {
        return await cloudRead<Found>(host, `/teams/${team}/environments/${envId}`)
      } catch (err) {
        return [403, 404].includes((err as { status?: number }).status ?? 0) ? null : 'failed'
      }
    }
    void Promise.all(teams.map(read)).then((all) => {
      if (!on) return
      const found = all.find((a): a is Found => !!a && a !== 'failed')
      setSaid({ of: envId, found: found ?? null, failed: !found && all.includes('failed') })
    })
    return () => {
      on = false
    }
  }, [host, envId, teams.join(), status.refreshed_at, tick])
  return [said?.of === envId ? said : null, () => setTick((t) => t + 1)]
}

/** An environment the project this screen is on doesn't have: where it is, and the way there. */
export function ElsewhereEnv({
  host,
  status,
  envId,
  go,
}: {
  host: Host
  status: Status
  envId: string
  go: (r: Route) => void
}) {
  const { error, switchTo, dialog } = useSwitch(host, status, go)
  // Out of date, or iii cloud wants a fresh sign-in: no opening it (the notes above say why).
  const locked = useLocked(host, status)
  const known = holderOf(status, envId)
  const [said, again] = useAsked(host, status, known ? null : envId)
  const found = said?.found
  const removed = !!found && (!!found.delete_after || ['deleting', 'deleted'].includes(found.status ?? ''))
  // Made in iii cloud since this screen read its project: read again, it opens by itself (D-369).
  const [looked, setLooked] = useState('')
  const isNew =
    !known && !!found && !removed && found.project_id === status.project?.cloud_project?.id && looked !== envId
  useEffect(() => {
    if (!isNew) return
    let on = true
    void hubOf(host)
      .refresh(true, true)
      .finally(() => on && setLooked(envId))
    return () => {
      on = false
    }
  }, [host, envId, isNew])
  // Another environment of a project that has its folder here.
  const place = found && !removed ? placesOf(status).find((p) => p.cp === found.project_id) : undefined
  const at =
    known ??
    (found && place && !place.missing && !place.lookOnly
      ? { key: place.key, name: place.name, env: found.name, payload: openPayload(place, envId) }
      : null)
  const home = { label: 'Back to Home', onClick: () => go({ at: 'start' as const }) }
  const open = at && {
    label: `Open ${at.name}`,
    onClick: () => switchTo(at.key, at.name, at.payload, at.env),
  }
  return (
    <div className="iii-cloud-body">
      {error ? <ErrorPanel error={error} /> : null}
      {at && !isNew ? (
        <EmptyState
          title={`${at.env} is in ${at.name}`}
          description="Open that project to see it. A running check, a deployment and your agent in this one keep going."
          action={locked || !open ? undefined : open}
        />
      ) : !said || isNew ? (
        <>
          <p className="iii-cloud-desc" role="status">
            <Spinner />
            {isNew ? `Opening ${found?.name}…` : 'Asking iii cloud where this environment is…'}
          </p>
          <Skeleton className="iii-cloud-skeleton" />
        </>
      ) : said.failed ? (
        <EmptyState
          title="Can't tell where this environment is"
          description="iii cloud didn't answer."
          action={{ label: 'Try again', onClick: again }}
        />
      ) : removed ? (
        <EmptyState
          title={`${found?.name ?? 'This environment'} was removed in iii cloud`}
          description="Nothing can deploy to it."
          action={home}
        />
      ) : found ? (
        <EmptyState
          title="Not in a project on this machine"
          description={`iii cloud has ${found.name}, and its project has no folder here. Add the project from Home.`}
          action={home}
        />
      ) : (
        <EmptyState
          title="iii cloud doesn't show this environment"
          description="It was removed, or the account signed in here isn't in its team."
          action={home}
        />
      )}
      {dialog}
    </div>
  )
}
