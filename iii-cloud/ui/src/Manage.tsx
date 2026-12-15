import type { Host } from '@iii-dev/console-ui'
import { Button, EmptyState, PageMain, Skeleton } from '@iii-dev/console-ui'
import { useContext, useEffect, useState } from 'react'
import { useCloud } from './api'
import { CommitList } from './CommitList'
import { useReportCounts } from './cloud'
import { compareUrl } from './commits'
import { DeploymentRecord, Deployments, useMembers } from './EnvDeploys'
import {
  blockedNext,
  crashLoopOf,
  liveOf,
  NextCard,
  nextAction,
  StateChip,
  servingOf,
  useDeployments,
  useEnvReads,
  useWatch,
  WatchStrip,
  WatchWarn,
} from './EnvOverview'
import { ActivityPlace, SettingsPlace } from './EnvPlaces'
import { EnvSettings } from './EnvSettings'
import { ActivityPanel, DataPanel, PlanIssues, usePlanBlock, WorkersPanel } from './EnvSide'
import { useActions, useLocked, useStale } from './hub'
import { LogsPage } from './Logs'
import {
  deletionsUrl,
  deployState,
  envPageUrl,
  isFailedDeploy,
  plainMessage,
  plural,
  rollbackTarget,
  servingId,
  shortDate,
  signInRequired,
  wayOf,
} from './model'
import { FailedActions, PromoteAction, useMissing, usePromote } from './NextActions'
import { DeploymentCard, NotDeployedCard, NoWorkersCard, OtherEnvironments, OverviewHead } from './Overview'
import { ProposedDialog } from './ProposedDialog'
import {
  ErrorPanel,
  Fresh,
  Guard,
  InShell,
  NewTabHint,
  Notice,
  PathBar,
  readOf,
  Spinner,
  StaleNotice,
  Unread,
  useSwitch,
} from './parts'
import { RetryDialog } from './RetryDialog'
import { RollbackDialog } from './RollbackDialog'
import { type AreaProps, envState, type Proposed, pathOf, type Route, type RouteAt } from './route'
import { useEnvLines } from './Sidebar'
import type { CloudDeployment, Deploy, Status, WorkerError } from './types'
import { useValues } from './ValuesEditor'
import { setRestarting } from './watched'

type ManageProps = AreaProps<RouteAt<'env' | 'secrets' | 'logs' | 'deployments' | 'activity' | 'settings'>>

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

/** An environment: what to do next, what is live, its deployments, and the way to its secrets and variables. */
function EnvHome({
  host,
  status,
  envId,
  go,
  narrow,
  propose,
}: {
  host: Host
  status: Status
  envId: string
  go: (r: Route) => void
  narrow: boolean
  /** What an agent proposed: its dialog opens on arrival. */
  propose?: Proposed
}) {
  const feed = useDeployments(host, status, envId)
  const cloud = feed.data
  const members = useMembers(host, status, cloud)
  const live = servingOf(status, envId, cloud?.deployments)
  const env = status.project?.environments.find((e) => e.id === envId)
  // A branch that deploys by pull request isn't checked on this machine: iii cloud's plan says what blocks it.
  const plan = usePlanBlock(host, status, envId, !!env && wayOf(status, env).way === 'pull_request')
  const vars = useCloud<{ variables: { type?: string }[] }>(host, status, envId, '/variables').data
  // Only the person's own names: iii cloud's built-ins (IIICLOUD_*) are filled in by it, not set by them.
  const ownVars = vars?.variables.filter((v) => v.type !== 'builtin').length ?? 0
  useReportCounts(envId, { secrets: vars ? ownVars : undefined })
  // The Deploy screen's count groups what a .env can fill on a first deploy: the card reads the same values.
  const c = status.check?.environment_id === envId ? status.check : null
  const first = !status.deploys.some((d) => d.environment_id === envId)
  // Also read while a value request waits, so a name iii cloud already has is not counted as missing.
  const waiting = status.secrets.some((r) => r.state === 'waiting')
  const values = useValues(host, status, (first || waiting) && c ? { manifest: c.manifest || null } : null)
  const { promote, read: promoteRead, retry: retryPromote } = usePromote(host, status, envId, live)
  const next = nextAction(status, envId, {
    promote,
    live,
    cloud: cloud?.deployments,
    members,
    values: values.data,
    valuesPending: first && !!c && !values.data,
    blocked: plan.issues ? { issues: plan.issues, source: plan.source } : null,
  })
  // The first 10 minutes of what went live are watched: the panel stands in for Live now, and a worker that keeps
  // restarting takes the Next card's place with the two ways out.
  const watch = useWatch(host, status, envId, live)
  // Nothing live (canvas Ov18): the cards say what comes, none shows an empty reading.
  // A deployment list that failed is not "nothing deployed": only an answer says Not deployed yet.
  const fresh = !live && !!env && !!cloud
  const feedRead = readOf(feed)
  // While the watch is open it reads the health and the machines itself, every 15 s: the side uses those.
  const reads = useEnvReads(host, status, envId, !!live && !watch.open, !!live)
  const health = watch.open ? watch.health : reads.health.data
  const machines = watch.open ? watch.machines : reads.machines
  const lines = useEnvLines()
  const [rollingBack, setRollingBack] = useState<CloudDeployment | null>(null)
  const [retrying, setRetrying] = useState<Deploy | null>(null)
  const failed = next.state === 'failed' ? (status.deploys.find((d) => d.id === next.deployId) ?? null) : null
  const missing = useMissing(host, status, envId, failed, live)
  const target = rollbackTarget(cloud?.deployments)
  // The warning card shows whenever iii cloud says a worker keeps restarting, in the window or after it; the quiet
  // watch strip is the window's only.
  const seen = watch.open ? watch.seen : live ? crashLoopOf(health, live.since) : null
  const restarting = !!seen?.names.length
  const names = restarting ? (seen?.names ?? []) : []
  useEffect(() => setRestarting(envId, names), [envId, names.join()])
  useEffect(() => () => setRestarting(envId, []), [envId])
  const activity = (
    <Guard host={host} what="Activity">
      <ActivityPanel
        host={host}
        status={status}
        envId={envId}
        go={go}
        foot={
          <>
            <span className="iii-cloud-grow">{`The newest entries of ${env?.name ?? 'this environment'}: checks here and deployments.`}</span>
            <button type="button" className="iii-cloud-linkbtn" onClick={() => go({ at: 'secrets', env: envId })}>
              {`Secrets & variables${ownVars ? ` · ${ownVars}` : ''}`}
            </button>
          </>
        }
      />
    </Guard>
  )
  return (
    <>
      <OverviewHead
        status={status}
        envId={envId}
        live={liveOf(cloud?.deployments, cloud?.next_cursor)}
        first={fresh}
        serving={!!live}
      />
      <Guard host={host} what="The environment's status">
        {restarting ? (
          <WatchWarn
            host={host}
            status={status}
            envId={envId}
            watch={{ ...watch, health, seen }}
            target={target}
            onRollback={setRollingBack}
            go={go}
          />
        ) : (next.state === 'current' || next.state === 'empty') && (promoteRead !== 'ok' || feedRead !== 'ok') ? (
          // "Nothing new to deploy" and "Nothing is live" are answers: a read that failed or is going says that instead.
          <Unread
            what={feedRead !== 'ok' ? 'what is deployed' : 'what the other environment has'}
            state={feedRead === 'failed' || promoteRead === 'failed' ? 'failed' : 'reading'}
            note={feed.error ? plainMessage(feed.error) : undefined}
            retry={() => {
              feed.refetch()
              retryPromote()
            }}
          />
        ) : (
          <NextCard
            host={host}
            status={status}
            envId={envId}
            next={next}
            go={go}
            buttons={
              failed ? (
                <FailedActions host={host} status={status} deploy={failed} go={go} onRetry={setRetrying} />
              ) : next.promote ? (
                <PromoteAction host={host} status={status} promote={next.promote} />
              ) : undefined
            }
          >
            {next.state === 'blocked' && plan.issues ? <PlanIssues issues={plan.issues} /> : null}
            {failed && live && env && missing.read && missing.commits?.length !== 0 ? (
              <CommitList
                status={status}
                heading={`In #${failed.number}, not live on ${env.name} yet${missing.commits ? `: ${plural(missing.commits.length, 'commit')} since #${live.number}` : ''}`}
                commits={missing.commits}
                compare={compareUrl(status, live.sha, failed.commit.sha)}
              />
            ) : null}
            {next.promote ? (
              <CommitList
                status={status}
                heading={`On ${next.promote.from.name}, not on ${next.promote.to.name}: ${plural(next.promote.commits.length, 'commit')}`}
                commits={next.promote.commits}
                compare={compareUrl(status, next.promote.target.sha, next.promote.serving.sha)}
              />
            ) : null}
          </NextCard>
        )}
      </Guard>
      {/* Something else comes first (the check waits for you, a deploy goes): what blocks the branch still shows. */}
      {plan.issues && next.state !== 'blocked' && !restarting ? (
        <NextCard
          host={host}
          status={status}
          envId={envId}
          next={{
            ...blockedNext(status, envId, { issues: plan.issues, source: plan.source }),
            action: undefined,
            wait: false,
          }}
          go={go}
          again={plan.again}
          label="Also"
        >
          <PlanIssues issues={plan.issues} />
        </NextCard>
      ) : null}
      <Guard host={host} what="Live now">
        {fresh && env ? (
          <NotDeployedCard env={env} />
        ) : live && env ? (
          <>
            {feedRead === 'failed' ? (
              <Unread
                what="the deployment list"
                state="failed"
                note={feed.error ? `${plainMessage(feed.error)} Roll back and the history wait for it` : undefined}
                retry={feed.refetch}
              />
            ) : null}
            <DeploymentCard
              host={host}
              status={status}
              envId={envId}
              envName={env.name}
              feed={cloud ?? null}
              members={members}
              go={go}
              rollback={target}
              onRollback={setRollingBack}
              histogram={reads.histogram}
              watch={watch.open ? <WatchStrip watch={watch} /> : null}
            />
          </>
        ) : !live && env ? (
          feedRead === 'failed' ? (
            <Unread what="what is deployed" state="failed" retry={feed.refetch} />
          ) : (
            <Skeleton className="iii-cloud-skeleton" />
          )
        ) : null}
      </Guard>
      {live ? (
        <Guard host={host} what="The workers">
          <WorkersPanel
            health={health}
            read={health ? 'ok' : watch.open ? (watch.healthError ? 'failed' : 'reading') : readOf(reads.health)}
            error={watch.open ? null : reads.health.error}
            retry={watch.open ? watch.readHealth : reads.health.refetch}
            machines={machines}
            narrow={narrow}
            restartUrl={env ? envPageUrl(status, '', env.name) : null}
          />
        </Guard>
      ) : null}
      {fresh ? (
        <>
          <div className="iii-cloud-ovcols">
            <NoWorkersCard envName={env?.name ?? 'it'} />
            {activity}
          </div>
          <OtherEnvironments status={status} envId={envId} lines={lines} go={go} />
        </>
      ) : (
        <>
          <div className="iii-cloud-ovcols">
            <div className="iii-cloud-envside">
              <Guard host={host} what="Data">
                <DataPanel host={host} status={status} envId={envId} />
              </Guard>
            </div>
            <OtherEnvironments status={status} envId={envId} lines={lines} go={go} />
          </div>
          {activity}
        </>
      )}
      {propose ? (
        <ProposedDialog
          host={host}
          status={status}
          envId={envId}
          propose={propose}
          cloud={cloud}
          restarting={names}
          onClose={() => go({ at: 'env', env: envId })}
        />
      ) : null}
      {retrying ? (
        <RetryDialog
          host={host}
          status={status}
          deploy={retrying}
          onClose={() => setRetrying(null)}
          onDone={(id) => {
            setRetrying(null)
            feed.refetch()
            if (id) go({ at: 'deploy', env: envId, deploy: id })
          }}
        />
      ) : null}
      {rollingBack ? (
        <RollbackDialog
          host={host}
          status={status}
          envId={envId}
          target={rollingBack}
          cloud={cloud}
          restarting={seen?.names ?? []}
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
        narrow={narrow}
        propose={route.at === 'env' ? route.propose : undefined}
      />
    ))
  const chip = record ? deployState(record, servingId(status, route.env, feed.data?.deployments)) : home ? live : null
  return (
    <>
      {/* The overview's head and the Deployments title row are their own titles (the top bar says where it is). */}
      {(home || ['deployments', 'secrets', 'activity', 'settings'].includes(route.at)) && inShell ? null : (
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
          {chip && !home && !(record && isFailedDeploy(record)) ? <StateChip live={chip} /> : null}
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
