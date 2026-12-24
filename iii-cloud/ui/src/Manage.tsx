import type { Host } from '@iii-dev/console-ui'
import { Button, EmptyState, PageMain, Skeleton } from '@iii-dev/console-ui'
import { useContext, useState } from 'react'
import { useCloud } from './api'
import { shortDate } from './asked'
import { DeploymentRecord, Deployments } from './EnvDeploys'
import { liveOf, StateChip, useDeployments } from './EnvOverview'
import { ActivityPlace, SettingsPlace } from './EnvPlaces'
import { EnvSettings } from './EnvSettings'
import { useActions, useLocked, useStale } from './hub'
import { LogsPage } from './Logs'
import { MachinesPlace } from './Machines'
import { deletionsUrl, deployState, isFailedDeploy, servingId, signInRequired } from './model'
import { EnvHome } from './Overview'
import { ErrorPanel, Fresh, InShell, NewTabHint, Notice, PathBar, Spinner, StaleNotice, useSwitch } from './parts'
import { ResourcesPlace } from './Resources'
import { RollbackDialog } from './RollbackDialog'
import { type AreaProps, envState, pathOf, type Route, type RouteAt } from './route'
import type { CloudDeployment, Status, WorkerError } from './types'

type ManageProps = AreaProps<
  RouteAt<'env' | 'secrets' | 'logs' | 'machines' | 'resources' | 'deployments' | 'activity' | 'settings'>
>

/** An environment of the project in use (its sidebar and tabs are the shell's, CloudPage) or its secrets and variables. */
/** What was just done, said on arrival (board Ov18): its first sentence leads, the rest is the detail. */
function ArrivalNote({ note, onDismiss }: { note: string; onDismiss: () => void }) {
  const [headline, ...rest] = note.split(/(?<=\.) /)
  return (
    <Notice
      variant="success"
      headline={headline}
      detail={rest.join(' ') || undefined}
      action={
        <Button size="sm" variant="ghost" onClick={onDismiss}>
          Dismiss
        </Button>
      }
    />
  )
}

export function ManageArea(props: ManageProps) {
  const { host, status, route } = props
  const { error, call } = useActions(host)
  const stale = useStale(host)
  // The arrival note (a project just added, an environment the agent selected), until dismissed.
  const [noteGone, setNoteGone] = useState<string | null>(null)
  const project = status.project
  if (!project) return null
  const deleted = status.problems?.find((p) => p.code === 'PROJECT_DELETED')
  const page = deleted ? (
    <div className="iii-cloud-body">
      <Deleted host={host} status={status} problem={deleted} />
    </div>
  ) : (
    <EnvPage {...props} />
  )
  const notes = [
    route.at === 'env' && route.note && route.note !== noteGone ? (
      <ArrivalNote key="note" note={route.note} onDismiss={() => setNoteGone(route.note ?? null)} />
    ) : null,
    stale ? <StaleNotice key="stale" host={host} status={status} /> : null,
    signInRequired(status) ? (
      <Notice
        key="signin"
        variant="alert"
        headline="Sign in to iii cloud again"
        detail="iii cloud no longer accepts your sign-in. Until you sign in, what it serves may be out of date and nothing can deploy."
        action={
          <Button
            variant="primary"
            size="sm"
            onClick={() => void call('connect', 'iii-cloud::connect', { method: 'browser' })}
          >
            Sign in again
          </Button>
        }
      />
    ) : null,
    error ? <ErrorPanel key="error" error={error} /> : null,
  ].filter(Boolean)
  return (
    <PageMain className="iii-cloud-main" data-stale={stale ? '' : undefined}>
      {notes.length ? <div className="iii-cloud-body iii-cloud-notes">{notes}</div> : null}
      {page}
    </PageMain>
  )
}

/** A project's or environment's deletion: when it can still be restored, from iii cloud's deletions. */
export function Deleted({ host, status, problem }: { host: Host; status: Status; problem: WorkerError }) {
  const p = status.project
  const project = problem.code === 'PROJECT_DELETED'
  const name = (project ? p?.cloud_project?.name : p?.environment?.name) ?? 'It'
  const list = useCloud<{
    deletions: {
      kind: string
      project?: { id: string } | null
      environment_id?: string | null
      restorable: boolean
      restorable_until: string | null
    }[]
  }>(host, status, null, '/deletions')
  const rec = list.data?.deletions.find((d) =>
    project
      ? d.kind === 'project' && d.project?.id === p?.cloud_project?.id
      : d.kind === 'environment' && d.environment_id === p?.environment?.id,
  )
  const until =
    rec?.restorable && rec.restorable_until
      ? `It can be restored until ${shortDate(rec.restorable_until)} in iii cloud's website. `
      : ''
  const url = deletionsUrl(status, p?.team?.slug)
  return (
    <Notice
      variant="alert"
      headline={`${name} was deleted in iii cloud`}
      detail={`${until}Nothing can deploy to it.`}
      action={
        url ? (
          <Button asChild variant="secondary" size="sm">
            <a href={url} target="_blank" rel="noreferrer">
              Open in iii cloud
              <NewTabHint />
            </a>
          </Button>
        ) : undefined
      }
    />
  )
}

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

/** An environment the project in use doesn't have (a chat card of another project): where it is, and the way there. */
function ElsewhereEnv({ host, status, route, go }: ManageProps) {
  const { error, switchTo, dialog } = useSwitch(host, status, go)
  // Out of date, or iii cloud wants a fresh sign-in: no opening it (the notes above say why).
  const locked = useLocked(host, status)
  const at = holderOf(status, route.env)
  return (
    <div className="iii-cloud-body">
      {error ? <ErrorPanel error={error} /> : null}
      {at ? (
        <EmptyState
          title={`${at.env} is in ${at.name}`}
          description="Open that project to see it. A running check, a deployment and your agent in this one keep going."
          action={
            locked
              ? undefined
              : { label: `Open ${at.name}`, onClick: () => switchTo(at.key, at.name, at.payload, at.env) }
          }
        />
      ) : (
        <EmptyState
          title="Not in a project on this machine"
          description="It may have been deleted, or it belongs to a project this machine hasn't used."
          action={{ label: 'Back to Home', onClick: () => go({ at: 'start' }) }}
        />
      )}
      {dialog}
    </div>
  )
}

/** The Deployments place: every deployment of the environment, newest first, and the rollback from its row. */
function DeploymentsPlace({
  host,
  status,
  envId,
  go,
  feed,
}: {
  host: Host
  status: Status
  envId: string
  go: (r: Route) => void
  feed: ReturnType<typeof useDeployments>
}) {
  const [rollingBack, setRollingBack] = useState<CloudDeployment | null>(null)
  const cloud = feed.data
  return (
    <>
      <Deployments
        host={host}
        status={status}
        envId={envId}
        cloud={cloud}
        failed={feed.error ?? false}
        retry={feed.refetch}
        go={go}
        onRollback={setRollingBack}
      />
      {rollingBack ? (
        <RollbackDialog
          host={host}
          status={status}
          envId={envId}
          target={rollingBack}
          cloud={cloud}
          restarting={[]}
          onClose={() => setRollingBack(null)}
          onDone={() => {
            setRollingBack(null)
            feed.refetch()
          }}
          onSeeDeployments={() => go({ at: 'deployments', env: envId })}
        />
      ) : null}
    </>
  )
}

/** One environment (its sidebar and tabs are the shell's, CloudPage), a deployment's record, or its secrets and variables. */
function EnvPage(props: ManageProps) {
  const { host, status, route, go, narrow } = props
  const project = status.project
  const state = envState(status, route.env)
  const env = project?.environments.find((e) => e.id === route.env)
  const feed = useDeployments(host, status, route.env)
  const inShell = useContext(InShell)
  if (state === 'unknown' || !project || !env) return <ElsewhereEnv {...props} />
  const selected = state === 'selected'
  const home = route.at === 'env' && !route.deploy
  const live = liveOf(feed.data?.deployments, feed.data?.next_cursor)
  const record =
    route.at === 'env' ? status.deploys.find((d) => d.id === route.deploy && d.environment_id === route.env) : undefined
  const gone = selected ? status.problems?.find((p) => p.code === 'ENVIRONMENT_DELETED') : undefined
  // Until the environment is the selected one (or when it is deleted) a page shows this instead of itself.
  const blocked = !selected ? (
    <>
      <p className="iii-cloud-desc" role="status">
        <Spinner />
        {`Opening ${env.name}…`}
      </p>
      <Skeleton className="iii-cloud-skeleton" />
    </>
  ) : gone ? (
    <Deleted host={host} status={status} problem={gone} />
  ) : null
  if (route.at === 'logs') return <LogsPage {...props} route={route} blocked={blocked} />
  const body =
    blocked ??
    (route.at === 'secrets' ? (
      <EnvSettings {...props} route={route} envId={route.env} />
    ) : route.at === 'machines' ? (
      <MachinesPlace host={host} status={status} envId={route.env} />
    ) : route.at === 'resources' ? (
      <ResourcesPlace host={host} status={status} envId={route.env} />
    ) : route.at === 'activity' ? (
      <ActivityPlace host={host} status={status} envId={route.env} go={go} />
    ) : route.at === 'settings' ? (
      <SettingsPlace host={host} status={status} envId={route.env} />
    ) : route.at === 'deployments' ? (
      <DeploymentsPlace host={host} status={status} envId={route.env} go={go} feed={feed} />
    ) : route.deploy ? (
      <DeploymentRecord host={host} status={status} envId={route.env} deployId={route.deploy} narrow={narrow} go={go} />
    ) : (
      <EnvHome
        host={host}
        status={status}
        envId={route.env}
        go={go}
        propose={route.at === 'env' ? route.propose : undefined}
        view={route.at === 'env' ? route.view : undefined}
      />
    ))
  const chip = record ? deployState(record, servingId(status, route.env, feed.data?.deployments)) : home ? live : null
  return (
    <>
      {/* The overview's head and the Deployments title row are their own titles (the top bar says where it is). */}
      {/* A failed record has the page head of its own (FailureCard); the Deployments tab is the way back. */}
      {((home || ['deployments', 'machines', 'resources', 'secrets', 'activity', 'settings'].includes(route.at)) &&
        inShell) ||
      (record && isFailedDeploy(record)) ? null : (
        <PathBar
          path={pathOf(route, status)}
          status={status}
          route={route}
          go={go}
          narrow={narrow}
          rule
          end={inShell ? undefined : <Fresh host={host} status={status} narrow={narrow} />}
        >
          {/* The overview says its state and address under the bar (the head; a phone's Live now card). */}
          {chip && !home ? <StateChip live={chip} /> : null}
        </PathBar>
      )}
      <div
        className="iii-cloud-body iii-cloud-mng iii-cloud-scroll iii-cloud-place"
        data-page={route.at === 'env' ? (route.deploy ? 'record' : 'env') : route.at}
      >
        {body}
      </div>
    </>
  )
}
