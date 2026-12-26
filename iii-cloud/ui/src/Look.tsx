// Details, in the Console, of a project this page is not on: it opens the project on the folder it is linked to. The
// deployment its line speaks of is read from iii cloud meanwhile, and stays when the project can't be opened here.

import type { Host } from '@iii-dev/console-ui'
import { Button, EmptyState, PageMain, Skeleton } from '@iii-dev/console-ui'
import { type ReactNode, type RefObject, useEffect } from 'react'
import { useCloud } from './api'
import * as cl from './cloud'
import { StateChip } from './EnvOverview'
import { failureTitle, fromFirstError, LogLines } from './FailureCard'
import { LOCKED_WHY, useLocked, useStale } from './hub'
import { deployState, isFailedDeploy, lapse, sha7, stageRows, when } from './model'
import { BackLink, ErrorPanel, LinkButton, Mono, RetryButton, StaleNotice, useSwitch } from './parts'
import type { Route, RouteAt } from './route'
import { type CloudEnv, openPayload, placesOf } from './Start'
import type { CloudDeployment, CloudLogPage, Deploy, DeploymentList, Status } from './types'

/** iii cloud's deployment as the worker's records have it, for the words and the stages every place shares. */
const asDeploy = (d: CloudDeployment): Deploy => ({
  ...d,
  commit: { sha: d.commit?.sha ?? '', message: d.commit?.message ?? null },
  status_detail: null,
  stages: (d.stages ?? []).map((s) => ({ ...s, detail: s.detail ?? null })),
  release_row: null,
  outcome: ['queued', 'in_progress', 'needs_action'].includes(d.status) ? 'running' : (d.status as Deploy['outcome']),
  error: d.error ?? null,
  log_tail: [],
  pr: null,
  replaced_by: null,
  approved_by_worker: false,
  checked_ready: false,
  console_url: '',
})

export function LookArea({
  host,
  status,
  route,
  go,
  refresh,
  arrived,
}: {
  host: Host
  status: Status
  route: RouteAt<'env'> & { of: NonNullable<RouteAt<'env'>['of']> }
  go: (r: Route) => void
  /** Asks the worker for its status again. */
  refresh: () => Promise<unknown> | undefined
  /** The person just asked for this place: it opens by itself, once. A reload, or a "no", leaves it to the button. */
  arrived: RefObject<boolean>
}) {
  const { project, number } = route.of
  const link = status.linked_projects?.find((p) => p.cloud_project_id === project)
  const place = placesOf(status).find((p) => p.cp === project)
  const team = place?.teamId ?? link?.team_id ?? null
  const name = place?.name ?? link?.cloud_project_name ?? 'the project'
  const { error, switching, switchTo, dialog } = useSwitch(host, status, go)
  const locked = useLocked(host, status)
  const stale = useStale(host)
  const read = (path: string | null) => (team && path ? `/teams/${team}${path}` : null)
  const envs = useCloud<{ environments: CloudEnv[] }>(host, status, null, read(`/projects/${project}/environments`))
  const all = envs.data?.environments
  const env = route.env ? all?.find((e) => e.id === route.env) : (all?.find((e) => e.production) ?? all?.[0])
  const envId = route.env || env?.id
  const at = envId ? `/environments/${envId}` : null
  const feed = useCloud<DeploymentList>(host, status, null, read(at && `${at}/deployments`))
  const list = feed.data?.deployments
  const found = number ? list?.find((d) => d.number === number) : list?.[0]
  const failed = found?.status === 'failed'
  const logs = useCloud<CloudLogPage>(host, status, null, read(failed ? `${at}/logs?deployment_id=${found.id}` : null))

  const where = env ? `${name} · ${env.name}` : name
  const slug = status.connection.teams.find((t) => t.id === team)?.slug
  const page =
    slug && link?.cloud_project_slug && env
      ? `${status.connection.cloud_url.replace(/\/$/, '')}/${slug}/${link.cloud_project_slug}/${env.name}/deployments`
      : null
  const inCloud = page ? (
    <LinkButton href={found ? `${page}/${found.number}` : page}>Open in iii cloud</LinkButton>
  ) : null
  // Without a folder of its repository there is nothing to open here: iii cloud's own page is the way on.
  const openIt =
    place && envId && !place.lookOnly && !place.missing
      ? () => switchTo(place.key, name, openPayload(place, envId), env?.name, { ...route, env: envId })
      : null
  const ready = !!openIt && !locked && status.project?.environment?.id !== envId
  useEffect(() => {
    if (!ready || !arrived.current) return
    arrived.current = false
    openIt?.()
    // Once, when it can be: what `openIt` holds may change under it.
  }, [ready])
  const open = openIt ? (
    <Button
      size="sm"
      variant="primary"
      disabled={locked || !!switching}
      title={locked ? LOCKED_WHY : undefined}
      onClick={openIt}
    >
      {`Open ${name}`}
    </Button>
  ) : null
  const shell = (title: string, chip: ReactNode, body: ReactNode) => (
    <PageMain className="iii-cloud-main" data-stale={stale ? '' : undefined}>
      <div className="iii-cloud-body iii-cloud-mng iii-cloud-scroll iii-cloud-place" data-page="look">
        <BackLink onClick={() => go({ at: 'start' })}>Home</BackLink>
        {stale ? <StaleNotice host={host} status={status} home /> : null}
        {error ? <ErrorPanel error={error} /> : null}
        <div className="iii-cloud-failure">
          <div className="iii-cloud-rec-head">
            <div className="iii-cloud-rec-title">
              <h2 className="iii-cloud-h">
                {title} {chip}
              </h2>
              <p className="iii-cloud-desc">{where}</p>
            </div>
            {open}
            {inCloud}
          </div>
          {body}
        </div>
      </div>
      {dialog}
    </PageMain>
  )
  const title = found || number ? `Deployment #${found?.number ?? number}` : 'Deployments'
  if (!team)
    return shell(
      title,
      null,
      <EmptyState
        title="This project can't be shown yet"
        description="It was linked a moment ago, or the account signed in on this machine isn't in its team."
        action={{ label: 'Try again', onClick: () => void refresh() }}
      />,
    )
  const refused = envs.error ?? feed.error
  if (refused && !list)
    return shell(
      title,
      null,
      <ErrorPanel
        error={refused}
        action={
          <RetryButton
            label="Try again"
            onRetry={() => {
              envs.refetch()
              feed.refetch()
              return undefined
            }}
          />
        }
      />,
    )
  if (all && !env)
    return shell(
      title,
      null,
      <EmptyState
        title={all.length ? 'That environment is gone' : 'No environment yet'}
        description={all.length ? `It was deleted from ${name} in iii cloud.` : `Nothing runs in ${name} yet.`}
      />,
    )
  if (!list) return shell(title, null, <Skeleton className="iii-cloud-skeleton" />)
  if (!found)
    return shell(
      title,
      null,
      <EmptyState
        title={number ? `Deployment #${number} is not among the latest ones` : 'Nothing was deployed yet'}
        description={
          number ? 'iii cloud keeps it: open it there to see it.' : `${where} has no deployment in iii cloud.`
        }
      />,
    )

  const d = asDeploy(found)
  const serving = list.find((x) => x.current)
  const lines = (logs.data?.lines ?? [])
    .slice(0, 20)
    .map((l) => l.message)
    .reverse()
  const bad = isFailedDeploy(d)
  const said = d.commit.message?.split('\n')[0]
  return shell(
    title,
    <StateChip live={deployState(found)} />,
    <cl.PeekColumns>
      <cl.PeekColumn label={bad ? 'Why it failed' : 'What it is'}>
        {bad ? <p className="iii-cloud-text">{failureTitle(d)}</p> : null}
        {bad && d.error?.hint ? <p className="iii-cloud-desc">{d.error.hint}</p> : null}
        {bad && d.error?.action ? <p className="iii-cloud-desc">{d.error.action}</p> : null}
        <p className={bad ? 'iii-cloud-desc' : 'iii-cloud-text'}>
          {d.commit.sha ? <Mono>{sha7(d.commit.sha)}</Mono> : null} {said ?? ''}
        </p>
        <p className="iii-cloud-desc">{`Started ${when(d.created_at)}`}</p>
        {found.current ? null : (
          <p className="iii-cloud-desc">
            {serving
              ? `${env?.name ?? 'The environment'} still serves #${serving.number}.`
              : feed.data?.next_cursor
                ? ''
                : 'Nothing is live there yet.'}
          </p>
        )}
      </cl.PeekColumn>
      <cl.PeekColumn label="Stages">
        <ul className="iii-cloud-peek-stages">
          {stageRows(d).map((r) => (
            <li key={r.key} data-tone={r.tone}>
              <span>{r.short}</span>
              <span className="iii-cloud-mono iii-cloud-faint">
                {r.tone === 'alert' ? (r.detail ?? 'failed') : r.ms != null ? lapse(r.ms) : r.time}
              </span>
            </li>
          ))}
        </ul>
      </cl.PeekColumn>
      {bad ? (
        <cl.PeekColumn label="The lines from the error">
          {lines.length ? (
            <LogLines lines={fromFirstError(lines)} />
          ) : (
            <p className="iii-cloud-desc">{logs.loading ? 'Reading…' : 'No lines were kept.'}</p>
          )}
        </cl.PeekColumn>
      ) : null}
    </cl.PeekColumns>,
  )
}
