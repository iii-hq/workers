// The environment's Overview in the cloud's look (canvas b03, b11): the page head, the KPI strip, the Next panel,
// Health, Workers, Data, the other environments, the deployment's facts and the activity. `EnvHome` composes them.

import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { ArrowUpRight, FolderOpen, GitBranch, GitCommitHorizontal, Rocket, ScrollText, Undo2 } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { useCloud } from './api'
import { clock } from './asked'
import { CommitList } from './CommitList'
import * as cl from './cloud'
import { compareUrl } from './commits'
import { useMembers } from './EnvDeploys'
import {
  blockedNext,
  crashLoopOf,
  failedNext,
  liveOf,
  NextCard,
  nextAction,
  servingLine,
  servingOf,
  useBars,
  useDeployments,
  useEnvReads,
  useSent,
  useWatch,
  WatchStrip,
  WatchWarn,
} from './EnvOverview'
import { PlanIssues, usePlanBlock } from './EnvSide'
import { blockingCount, type CheckStand, checkStand } from './findings'
import { FixLineCard, useUnfixed } from './fixLine'
import { OpenInIde, workspaceDir } from './ide'
import { useFix } from './miniState'
import {
  ago,
  barLeft,
  cloudStageLabel,
  DOING,
  deployOrigin,
  envPageUrl,
  failsThereToo,
  healthNow,
  lapse,
  needsAction,
  plainMessage,
  plural,
  projectName,
  rollbackTarget,
  sha7,
  sourceLabel,
  type Tone,
  tilde,
  took,
  wayOf,
  when,
} from './model'
import { FailedActions, PromoteAction, useMissing, usePromote } from './NextActions'
import {
  ActivityList,
  cloudTone,
  DataList,
  FolderPanel,
  HealthStrip,
  OtherEnvironments,
  WorkersTable,
} from './OverviewPanels'
import { ProposedDialog } from './ProposedDialog'
import { Guard, Mono, NewTabHint, readOf } from './parts'
import { RetryDialog } from './RetryDialog'
import { RollbackDialog } from './RollbackDialog'
import type { OverviewView, Proposed, Route } from './route'
import { useEnvLines } from './Sidebar'
import { Timeline } from './Timeline'
import type { CloudDeployment, Deploy, DeploymentList, Domains, Members, SitePreview, Status } from './types'
import { useValues } from './ValuesEditor'
import { setRestarting } from './watched'

type Serving = NonNullable<ReturnType<typeof servingOf>>

/** The project's page head: repository and branch as written, the project, its state, the address line, and the actions. */
export function OverviewHead({
  status,
  envId,
  live,
  fresh,
  serving,
  feed,
  members,
  go,
  rollback,
  onRollback,
  view,
  onView,
}: {
  status: Status
  envId: string
  live: { label: string; tone: Tone } | null
  /** Nothing deployed and nothing checked (canvas Ov18): the line says where it deploys from. */
  fresh: boolean
  serving: Serving | null
  feed: DeploymentList | null
  members: Members | null
  go: (r: Route) => void
  /** The deployment a rollback would bring back; null: none can be. */
  rollback: CloudDeployment | null
  onRollback: (d: CloudDeployment) => void
  /** Health (none) or Timeline: the page's two views of the same reads. */
  view?: OverviewView
  onView: (v: OverviewView | undefined) => void
}) {
  const p = status.project
  const env = p?.environments.find((e) => e.id === envId)
  if (!p || !env) return null
  const url = p.environment?.id === envId ? p.environment.url : null
  const origin = serving
    ? deployOrigin(
        status,
        { id: serving.id, type: feed?.deployments.find((d) => d.id === serving.id)?.type },
        feed?.deployments.find((d) => d.id === serving.id),
        members,
      )
    : null
  const address = url?.replace(/^https?:\/\//, '')
  return (
    <cl.PageHead
      eyebrow={
        <span className="cl-ov-written">
          <FolderOpen aria-hidden />
          {`${tilde(p.path)} · ${p.repository} · `}
          <GitBranch aria-hidden />
          {env.branch || sourceLabel(status, env.name)}
        </span>
      }
      title={projectName(status)}
      pill={
        fresh ? (
          <cl.StatePill tone="idle">Not deployed yet</cl.StatePill>
        ) : live ? (
          <cl.StatePill tone={cloudTone(live.tone)}>{live.label}</cl.StatePill>
        ) : null
      }
      sub={
        fresh || !serving ? (
          <span className="cl-ov-written">
            {[env.name, `deploys from ${env.branch}`, p.team ? `team ${p.team.name}` : null]
              .filter(Boolean)
              .join(' · ')}
          </span>
        ) : (
          <>
            {address && url ? (
              <>
                <a className="cl-ov-address" href={url} target="_blank" rel="noreferrer">
                  {address}
                  <ArrowUpRight aria-hidden />
                  <NewTabHint />
                </a>
                <span className="cl-ov-dot">·</span>
              </>
            ) : null}
            <span className="cl-ov-written">{`#${serving.number}`}</span>
            <span className="cl-ov-dot">·</span>
            <span className="cl-ov-written">{sha7(serving.sha)}</span>
            {origin?.by || serving.since ? (
              <span>{` ${origin?.by ? `by ${origin.by}, ` : ''}${ago(serving.since)}`}</span>
            ) : null}
          </>
        )
      }
      actions={
        <>
          <cl.ViewToggle<'health' | OverviewView>
            value={view ?? 'health'}
            onChange={(v) => onView(v === 'timeline' ? v : undefined)}
            options={[
              { value: 'health', label: 'Health' },
              { value: 'timeline', label: 'Timeline' },
            ]}
          />
          {serving ? (
            <>
              <Button
                variant="secondary"
                onClick={() => go({ at: 'logs', env: envId, deploy: serving.id, source: 'worker', level: 'warn' })}
              >
                <ScrollText aria-hidden />
                Logs
              </Button>
              {rollback ? (
                <Button variant="secondary" onClick={() => onRollback(rollback)}>
                  <Undo2 aria-hidden />
                  {`Roll back to #${rollback.number}`}
                </Button>
              ) : null}
              {url ? (
                <Button variant="secondary" asChild>
                  <a href={url} target="_blank" rel="noreferrer">
                    Visit
                    <ArrowUpRight aria-hidden />
                    <NewTabHint />
                  </a>
                </Button>
              ) : null}
            </>
          ) : null}
        </>
      }
    />
  )
}

const DOMAIN: Record<string, [string, cl.CloudTone]> = {
  pending_dns: ['waiting for DNS', 'warn'],
  verifying: ['verifying', 'warn'],
  failed: ['failed', 'alert'],
}

const CHECK_TONE: Record<CheckStand, cl.CloudTone> = {
  none: 'idle',
  running: 'info',
  live: 'ok',
  passed: 'ok',
  fix: 'alert',
  plan: 'warn',
  not_ready: 'alert',
}

/** The five cells under the head: what serves, the check, the workers, the engine and the logs' errors. */
function EnvKpis({
  status,
  envId,
  serving,
  cloud,
  health,
  machines,
  histogram,
}: {
  status: Status
  envId: string
  serving: Serving | null
  cloud: DeploymentList['deployments'] | null | undefined
  health: ReturnType<typeof useEnvReads>['health']['data']
  machines: ReturnType<typeof useEnvReads>['machines']
  histogram: ReturnType<typeof useEnvReads>['histogram']
}) {
  const c = status.check?.environment_id === envId ? status.check : null
  const n = blockingCount(status, envId)
  const stand = checkStand(status, envId, serving, cloud)
  const ws = health?.workers ?? []
  const up = ws.filter((w) => w.ready).length
  const groups = machines?.groups ?? []
  const count = groups.reduce((s, g) => s + g.replicas.current, 0)
  const b = histogram?.buckets ?? []
  const errors = b.reduce((s, x) => s + x.error, 0)
  const warns = b.reduce((s, x) => s + x.warn, 0)
  const days = histogram ? Math.max(1, Math.round((b.length * histogram.step_seconds) / 86_400)) : 0
  const engine = machines?.engine
  return (
    <cl.KpiStrip label="Environment">
      <cl.Kpi
        label="Current deployment"
        tone={serving ? 'ok' : 'idle'}
        value={serving ? `#${serving.number} · Ready` : 'None yet'}
        sub={serving ? (serving.message?.split('\n')[0] ?? sha7(serving.sha)) : 'Nothing is live'}
      />
      <cl.Kpi
        label="Check"
        tone={CHECK_TONE[stand]}
        value={
          !c
            ? 'Not checked'
            : stand === 'running'
              ? 'Checking'
              : `${sha7(c.commit)} ${stand === 'fix' ? plural(n, 'problem') : stand === 'plan' ? 'plan passed' : stand === 'not_ready' ? 'not ready' : stand}`
        }
        sub={
          stand === 'live'
            ? 'Nothing new to deploy'
            : stand === 'plan'
              ? (failsThereToo(c?.run?.error?.code)?.what ??
                `the local run ${c?.run ? "didn't finish" : "hasn't started"}`)
              : c
                ? `here at ${clock(c.checked_at)}, the way iii cloud runs it`
                : serving
                  ? 'Check before the next deploy'
                  : 'Check before the first deploy'
        }
      />
      <cl.Kpi
        label="Workers"
        tone={
          !health
            ? 'idle'
            : health.status === 'healthy'
              ? 'ok'
              : health.status === 'degraded'
                ? 'warn'
                : health.status === 'stopped'
                  ? 'idle'
                  : 'alert'
        }
        value={health ? (health.status === 'stopped' ? 'Stopped' : `${up} of ${ws.length} up`) : serving ? '—' : 'None'}
        sub={health ? (count ? plural(count, 'machine') : '') : serving ? 'Not read' : 'Nothing runs yet'}
      />
      <cl.Kpi
        label="Engine"
        tone={engine ? (engine.status === 'ready' ? 'ok' : engine.status === 'stopped' ? 'idle' : 'alert') : 'idle'}
        value={engine ? `${engine.status === 'ready' ? 'Running' : cap(engine.status)} · iii ${engine.version}` : '—'}
        sub={engine?.restarted_at ? `restarted ${ago(engine.restarted_at)}` : engine ? '' : 'Not read'}
      />
      <cl.Kpi
        label={histogram ? `Logs · ${days} ${days === 1 ? 'day' : 'days'}` : 'Logs'}
        tone={histogram ? (errors ? 'alert' : 'ok') : 'idle'}
        value={histogram ? plural(errors, 'error') : '—'}
        sub={histogram ? plural(warns, 'warning') : 'Not read'}
      />
    </cl.KpiStrip>
  )
}
const cap = (s: string) => `${s.charAt(0).toUpperCase()}${s.slice(1)}`

/** What the environment's address answers, read once per address: the deployment panel's preview. */
function useSitePreview(host: Host, envId: string, url: string | null) {
  const [preview, setPreview] = useState<SitePreview | null>(null)
  useEffect(() => {
    setPreview(null)
    if (!url) return
    let on = true
    host.iii
      .call<SitePreview>('iii-cloud::site::preview', { environment_id: envId })
      .then((r) => on && setPreview(r))
      .catch(() => undefined)
    return () => {
      on = false
    }
  }, [host, envId, url])
  return preview
}

/**
 * The deployment that serves, as facts (address and domains, when and by what it was made, how long it took, whether
 * the check ran here, its source and commit), with the first 10 minutes' watch and the one going on under its head.
 */
export function DeploymentPanel({
  host,
  status,
  envId,
  envName,
  feed,
  members,
  go,
  watch,
}: {
  host: Host
  status: Status
  envId: string
  envName: string
  feed: DeploymentList | null
  members: Members | null
  go: (r: Route) => void
  /** Under the head: the first 10 minutes of the one that serves, quietly. */
  watch?: React.ReactNode
}) {
  const domains = useCloud<Domains>(host, status, envId, '/domains').data?.domains ?? []
  const bars = useBars(status, envId)
  const url = status.project?.environment?.id === envId ? status.project.environment.url : null
  const preview = useSitePreview(host, envId, url)
  const serving = servingOf(status, envId, feed?.deployments)
  if (!serving) return null
  // One going on: a line under the head says where it is and when it should be live (canvas Ov2).
  // One held for an action is the Next panel's: it waits, it does not go.
  const running = status.deploys.find((d) => d.environment_id === envId && d.outcome === 'running' && !needsAction(d))
  // A push from elsewhere shows its progress in the Next panel (Ov4): this would draw it twice.
  const going =
    running &&
    deployOrigin(
      status,
      running,
      feed?.deployments.find((d) => d.id === running.id),
      members,
    ).from !== 'push'
      ? running
      : undefined
  let goingLine = ''
  if (going) {
    const parts = bars.parts(going)
    const left = parts.some((x) => x.state !== 'done') ? barLeft(parts) : 0
    const stage = going.stages.find((x) => x.status === 'in_progress' || x.status === 'running')
    const by = deployOrigin(
      status,
      going,
      feed?.deployments.find((d) => d.id === going.id),
      members,
    ).by
    goingLine = [
      stage ? (DOING[stage.name] ?? cloudStageLabel(stage.name)) : null,
      `${took(bars.now - Date.parse(going.created_at))} so far`,
      `started${by ? ` by ${by}` : ''} at ${clock(going.created_at)}`,
      left > 0
        ? `about ${took(Math.max(10_000, Math.round(left / 10_000) * 10_000))} left, live around ${clock(new Date(bars.now + left).toISOString())}`
        : null,
      `${envName} keeps serving #${serving.number} until #${going.number} is live`,
    ]
      .filter(Boolean)
      .join(' · ')
  }
  const cloud = feed?.deployments.find((d) => d.id === serving.id) ?? null
  const origin = deployOrigin(status, { id: serving.id, type: cloud?.type }, cloud, members)
  const started = cloud?.started_at ?? cloud?.created_at
  const length = started && cloud?.finished_at ? Date.parse(cloud.finished_at) - Date.parse(started) : null
  const branch = cloud?.commit?.branch
  // The site beside its facts: the page itself when it answers and lets itself be framed, else its og:image.
  const shot =
    preview?.framable && preview.status < 400 ? (
      <iframe
        src={preview.url}
        title={`Preview of ${preview.title ?? preview.url}`}
        loading="lazy"
        sandbox="allow-scripts allow-same-origin"
        referrerPolicy="no-referrer"
        tabIndex={-1}
        aria-hidden
      />
    ) : preview?.image ? (
      <img src={preview.image} alt="" referrerPolicy="no-referrer" aria-hidden />
    ) : null
  return (
    <cl.Panel
      title="Deployment"
      end={
        <Button variant="ghost" size="sm" onClick={() => go({ at: 'deployments', env: envId })}>
          View deployments
        </Button>
      }
      aria-label={`${envName} deployment`}
      role="region"
    >
      {going ? (
        <div className="cl-ov-going">
          <cl.StatePill tone="info">{`#${going.number} In progress`}</cl.StatePill>
          <span className="cl-ov-sub">{goingLine}</span>
          <Button variant="ghost" size="sm" onClick={() => go({ at: 'deploy', env: envId, deploy: going.id })}>
            Follow
          </Button>
        </div>
      ) : null}
      {shot ? <div className="cl-ov-shot">{shot}</div> : null}
      <p className="cl-ov-sub">{servingLine(status, serving, feed, members)}</p>
      {watch}
      <cl.Facts>
        <cl.Fact label="Deployment">
          {`#${serving.number} · `}
          <Mono>{sha7(serving.sha)}</Mono>
        </cl.Fact>
        {url || domains.length ? (
          <cl.Fact label="Address">
            <span className="cl-ov-list">
              {url ? (
                <a className="iii-cloud-link iii-cloud-strong" href={url} target="_blank" rel="noreferrer">
                  {url.replace(/^https?:\/\//, '')}
                  <NewTabHint />
                </a>
              ) : null}
              {domains.map((d) => {
                const [word, tone] = DOMAIN[d.status] ?? [d.status === 'active' ? null : d.status, 'warn']
                return word ? (
                  <span key={d.id} className="cl-ov-state">
                    <cl.Dot tone={tone as cl.CloudTone} />
                    {d.hostname}
                    <span className="cl-ov-sub">{word}</span>
                  </span>
                ) : (
                  <a
                    key={d.id}
                    className="iii-cloud-link"
                    href={`https://${d.hostname}`}
                    target="_blank"
                    rel="noreferrer"
                  >
                    {d.hostname}
                    <NewTabHint />
                  </a>
                )
              })}
            </span>
          </cl.Fact>
        ) : null}
        <cl.Fact label="Created">{`${when(cloud?.created_at ?? serving.since)} · ${origin.origin}`}</cl.Fact>
        <cl.Fact label="Duration">{length != null ? lapse(length) : '—'}</cl.Fact>
        <cl.Fact label="Checked">{origin.checked ? 'On this machine, passed' : 'Not checked here'}</cl.Fact>
        <cl.Fact label="Source">
          <span className="cl-ov-list">
            {branch ? (
              <span className="cl-ov-state">
                <GitBranch aria-hidden />
                {branch}
              </span>
            ) : null}
            <span className="cl-ov-state">
              <GitCommitHorizontal aria-hidden />
              <Mono>{sha7(serving.sha)}</Mono>
              <span className="cl-ov-clip">{serving.message?.split('\n')[0] ?? ''}</span>
              <OpenInIde
                host={host}
                context={
                  workspaceDir(status)
                    ? { type: 'commit', cwd: workspaceDir(status) as string, sha: serving.sha }
                    : null
                }
                what={`commit ${sha7(serving.sha)}`}
              />
            </span>
          </span>
        </cl.Fact>
      </cl.Facts>
    </cl.Panel>
  )
}

/** The Deployment panel of an environment that has nothing deployed (canvas Ov18). */
export function NotDeployedPanel({ env }: { env: { name: string; branch: string; production?: boolean } }) {
  return (
    <cl.Panel title="Deployment" aria-label="Deployment" role="region">
      <p className="cl-ov-strong">Not deployed yet</p>
      <p className="cl-ov-sub">
        {env.production
          ? `It deploys when a pull request into ${env.branch} is merged.`
          : `The first deployment starts after the check passes. ${env.name} deploys from ${env.branch}.`}
      </p>
    </cl.Panel>
  )
}

/** The Workers panel of an environment that runs nothing yet (canvas Ov18). */
export function NoWorkersPanel({ envName }: { envName: string }) {
  return (
    <cl.Panel title="Workers" aria-label="No workers yet" role="region">
      <p className="cl-ov-sub">{`They show here once ${envName} runs.`}</p>
    </cl.Panel>
  )
}

/** An environment: what to do next, what is live, its health, its workers and data, and its activity. */
export function EnvHome({
  host,
  status,
  envId,
  go,
  propose,
  view,
}: {
  host: Host
  status: Status
  envId: string
  go: (r: Route) => void
  /** What an agent proposed: its dialog opens on arrival. */
  propose?: Proposed
  /** The Overview's second view, from the address. */
  view?: OverviewView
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
  cl.useReportCounts(envId, { secrets: vars ? ownVars : undefined })
  // The Deploy screen's count groups what a .env can fill on a first deploy: the card reads the same values.
  const c = status.check?.environment_id === envId ? status.check : null
  const first = !status.deploys.some((d) => d.environment_id === envId)
  // Also read while a value request waits, so a name iii cloud already has is not counted as missing.
  const waiting = status.secrets.some((r) => r.state === 'waiting')
  const values = useValues(host, status, (first || waiting) && c ? { manifest: c.manifest || null } : null)
  const { promote, read: promoteRead, retry: retryPromote } = usePromote(host, status, envId, live)
  const fix = useFix()
  const sent = useSent(status, envId, fix)
  const next = nextAction(status, envId, {
    promote,
    fix,
    sent,
    live,
    cloud: cloud?.deployments,
    members,
    values: values.data,
    valuesPending: first && !!c && !values.data,
    blocked: plan.issues ? { issues: plan.issues, source: plan.source } : null,
  })
  // The first 10 minutes of what went live are watched: the strip stands in the deployment panel, and a worker that
  // keeps restarting takes the Next panel's place with the two ways out.
  const watch = useWatch(host, status, envId, live)
  // Nothing live (canvas Ov18): the panels say what comes, none shows an empty reading.
  // A deployment list that failed is not "nothing deployed": only an answer says Not deployed yet.
  const fresh = !live && !!env && !!cloud
  const feedRead = readOf(feed)
  const loading = !live && !!env && !cloud && feedRead !== 'failed'
  // While the watch is open it reads the health and the machines itself, every 15 s: the page uses those.
  const reads = useEnvReads(host, status, envId, !!live && !watch.open, !!live)
  const health = healthNow(watch.open ? watch.health : reads.health.data, live?.since)
  const machines = watch.open ? watch.machines : reads.machines
  const lines = useEnvLines()
  const [rollingBack, setRollingBack] = useState<CloudDeployment | null>(null)
  const [retrying, setRetrying] = useState<Deploy | null>(null)
  const failed = next.state === 'failed' ? (status.deploys.find((d) => d.id === next.deployId) ?? null) : null
  // Another fix comes first: the newest failure keeps its own way to be fixed, under it (D-158).
  const besides = ['fix', 'agent', 'you'].includes(next.state)
    ? failedNext(status, envId, { live, cloud: cloud?.deployments })
    : null
  const unfixed = status.deploys.find((d) => d.id === besides?.deployId)
  const offer = useUnfixed(status, unfixed)
  const missing = useMissing(host, status, envId, failed, live)
  const target = rollbackTarget(cloud?.deployments)
  // The warning panel shows whenever iii cloud says a worker keeps restarting, in the window or after it; the quiet
  // watch strip is the window's only.
  const seen = watch.open ? watch.seen : live ? crashLoopOf(health, live.since) : null
  const restarting = !!seen?.names.length
  const names = restarting ? (seen?.names ?? []) : []
  useEffect(() => setRestarting(envId, names), [envId, names.join()])
  useEffect(() => () => setRestarting(envId, []), [envId])
  const activity = (
    <Guard host={host} what="Activity">
      <ActivityList
        host={host}
        status={status}
        envId={envId}
        go={go}
        limit={5}
        foot={`The newest entries of ${env?.name ?? 'this environment'}: checks here and deployments.`}
      />
    </Guard>
  )
  const others = <OtherEnvironments status={status} envId={envId} lines={lines} go={go} />
  return (
    <div className="cl-ov cl-ov-home">
      <OverviewHead
        status={status}
        envId={envId}
        live={liveOf(cloud?.deployments, cloud?.next_cursor)}
        fresh={fresh}
        serving={live}
        feed={cloud ?? null}
        members={members}
        go={go}
        rollback={live ? target : null}
        onRollback={setRollingBack}
        view={view}
        onView={(v) => go({ at: 'env', env: envId, ...(v ? { view: v } : {}) })}
      />
      {view === 'timeline' ? (
        <Guard host={host} what="The timeline">
          <Timeline host={host} status={status} envId={envId} go={go} />
        </Guard>
      ) : (
        <>
          <EnvKpis
            status={status}
            envId={envId}
            serving={live}
            cloud={cloud?.deployments}
            health={health ?? null}
            machines={machines ?? null}
            histogram={reads.histogram}
          />
          <div className="cl-ov-next">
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
              ) : (next.state === 'current' || next.state === 'empty') &&
                (promoteRead !== 'ok' || feedRead !== 'ok') ? (
                // "Nothing new to deploy" and "Nothing is live" are answers: a read that failed or is going says that instead.
                <cl.Unread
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
                    ) : next.state === 'fix' && fix?.next ? (
                      <Button variant="primary" size="sm" disabled={fix.next.busy} onClick={fix.next.run}>
                        {fix.deploys ? <Rocket aria-hidden /> : null}
                        {fix.next.label}
                      </Button>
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
            <FixLineCard host={host} status={status} />
            {besides && unfixed && offer && !restarting ? (
              <NextCard
                host={host}
                status={status}
                envId={envId}
                next={besides}
                go={go}
                label="Also"
                buttons={
                  <FailedActions host={host} status={status} deploy={unfixed} go={go} onRetry={setRetrying} peek />
                }
              />
            ) : null}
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
          </div>
          {live ? (
            <Guard host={host} what="Health">
              <HealthStrip host={host} status={status} envId={envId} />
            </Guard>
          ) : null}
          <Guard host={host} what="Live now">
            {fresh && env ? (
              <NotDeployedPanel env={env} />
            ) : live && env ? (
              feedRead === 'failed' ? (
                <cl.Unread
                  what="the deployment list"
                  state="failed"
                  note={feed.error ? `${plainMessage(feed.error)} Roll back and the history wait for it` : undefined}
                  retry={feed.refetch}
                />
              ) : null
            ) : !live && env ? (
              feedRead === 'failed' ? (
                <cl.Unread what="what is deployed" state="failed" retry={feed.refetch} />
              ) : null
            ) : null}
          </Guard>
          <div className="cl-ov-cols">
            <div className="cl-ov-col">
              {live ? (
                <Guard host={host} what="The workers">
                  <WorkersTable
                    health={health ?? null}
                    read={
                      health ? 'ok' : watch.open ? (watch.healthError ? 'failed' : 'reading') : readOf(reads.health)
                    }
                    error={watch.open ? null : reads.health.error}
                    retry={watch.open ? watch.readHealth : reads.health.refetch}
                    machines={machines ?? null}
                    restartUrl={env ? envPageUrl(status, '', env.name) : null}
                  />
                </Guard>
              ) : fresh ? (
                <NoWorkersPanel envName={env?.name ?? 'it'} />
              ) : loading ? (
                <cl.PanelSkeleton rows={3} label="Reading the workers" />
              ) : null}
              {activity}
            </div>
            <div className="cl-ov-col">
              {fresh ? null : (
                <Guard host={host} what="Data">
                  <DataList host={host} status={status} envId={envId} />
                </Guard>
              )}
              {others}
              <FolderPanel host={host} status={status} envId={envId} />
              {loading ? <cl.PanelSkeleton rows={3} label="Reading the deployment" /> : null}
              {live && env ? (
                <Guard host={host} what="The deployment">
                  <DeploymentPanel
                    host={host}
                    status={status}
                    envId={envId}
                    envName={env.name}
                    feed={cloud ?? null}
                    members={members}
                    go={go}
                    watch={watch.open ? <WatchStrip watch={watch} /> : null}
                  />
                </Guard>
              ) : null}
            </div>
          </div>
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
    </div>
  )
}
