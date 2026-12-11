// The environment's overview in iii cloud's console layout (canvas page "Overview, like iii cloud"): the head, the
// deployment that serves, and the project's other environments. The rest of the page reuses its panels.

import type { Host } from '@iii-dev/console-ui'
import { Panel, PanelHeader } from '@iii-dev/console-ui'
import {
  ArrowRight,
  BookMarked,
  ExternalLink,
  GitBranch,
  GitCommitHorizontal,
  Logs,
  Plus,
  Undo2,
} from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { useCloud } from './api'
import { clock } from './asked'
import { servingLine, servingOf, useBars } from './EnvOverview'
import { OpenInIde, workspaceDir } from './ide'
import {
  barLeft,
  cloudStageLabel,
  DOING,
  deployOrigin,
  envPageUrl,
  type Live,
  lapse,
  needsAction,
  plural,
  projectName,
  sha7,
  type Tone,
  took,
  when,
} from './model'
import { newEnvironmentWhy } from './NewEnvDialog'
import { Dot, Mono, NewTabHint, PlaceTitle, SectionCard, StatePill } from './parts'
import type { Route } from './route'
import type { CloudDeployment, DeploymentList, Domains, LogHistogram, Members, SitePreview, Status } from './types'

/** The project, its repository and environment with its state, then the console's link and the site's. */
export function OverviewHead({
  status,
  envId,
  live,
  first,
  serving = true,
}: {
  status: Status
  envId: string
  live: Live | null
  /** Nothing deployed and nothing checked (canvas Ov18): the line says where it deploys from. */
  first?: boolean
  /** Something is live: only then is there a site to visit. */
  serving?: boolean
}) {
  const p = status.project
  const env = p?.environments.find((e) => e.id === envId)
  if (!p || !env) return null
  const url = p.environment?.id === envId ? p.environment.url : null
  const console = envPageUrl(status, '', env.name)
  return (
    <PlaceTitle
      title={projectName(status)}
      line={
        first ? (
          <>
            <StatePill state={{ label: 'Not deployed yet', tone: 'ghost' }} ring />
            <span>
              {[env.name, `deploys from ${env.branch}`, p.team ? `team ${p.team.name}` : null]
                .filter(Boolean)
                .join(' · ')}
            </span>
          </>
        ) : (
          <>
            {/* A project named after its repository says it once. */}
            {p.repository === projectName(status) ? null : (
              <span className="iii-cloud-row">
                <BookMarked aria-hidden />
                {p.repository}
              </span>
            )}
            <span>{`${env.name} environment`}</span>
            {live ? <StatePill state={live} /> : null}
          </>
        )
      }
    >
      {console ? (
        <a className="iii-cloud-ovlink" href={console} target="_blank" rel="noreferrer">
          <ExternalLink aria-hidden />
          Open in iii cloud
          <NewTabHint />
        </a>
      ) : null}
      {url && serving ? (
        <a className="iii-cloud-ovlink" data-primary="" href={url} target="_blank" rel="noreferrer">
          Visit
          <ExternalLink aria-hidden />
          <NewTabHint />
        </a>
      ) : null}
    </PlaceTitle>
  )
}

const DOMAIN: Record<string, [string, Tone]> = {
  pending_dns: ['waiting for DNS', 'warn'],
  verifying: ['verifying', 'warn'],
  failed: ['failed', 'alert'],
}

/**
 * The deployment that serves, as iii cloud's "Production deployment" card: the address on the left, what it is on the
 * right, the logs and the rollback under it. One going on is the Next card's, above.
 */
export function DeploymentCard({
  host,
  status,
  envId,
  envName,
  feed,
  members,
  go,
  rollback,
  onRollback,
  histogram,
  watch,
}: {
  host: Host
  status: Status
  envId: string
  envName: string
  feed: DeploymentList | null
  members: Members | null
  go: (r: Route) => void
  /** The deployment a rollback would bring back; null: none can be. */
  rollback: CloudDeployment | null
  onRollback: (d: CloudDeployment) => void
  /** Warnings and errors per few hours: the counts beside Logs. */
  histogram: LogHistogram | null
  /** In the tile, under its address: the first 10 minutes of the one that serves, quietly. */
  watch?: ReactNode
}) {
  const domains = useCloud<Domains>(host, status, envId, '/domains').data?.domains ?? []
  const bars = useBars(status, envId)
  const url = status.project?.environment?.id === envId ? status.project.environment.url : null
  const preview = useSitePreview(host, envId, url)
  const serving = servingOf(status, envId, feed?.deployments)
  if (!serving) return null
  // One going on: a strip under the header says where it is and when it should be live (canvas Ov2).
  // One held for an action is the Next card's: it waits, it does not go.
  const running = status.deploys.find((d) => d.environment_id === envId && d.outcome === 'running' && !needsAction(d))
  // A push from elsewhere shows its progress in the Next card (Ov4): the strip would draw it twice.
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
  const Tile = url ? 'a' : 'div'
  // The site under its tile: the page itself when it answers and lets itself be framed, else its og:image.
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
  const branch = cloud?.commit.branch
  const tile = (
    <Tile className="iii-cloud-deptile" {...(url ? { href: url, target: '_blank', rel: 'noreferrer' } : {})}>
      <span className="iii-cloud-row iii-cloud-strong">
        <Dot tone="ok" />
        Live
      </span>
      <span className="iii-cloud-grow" />
      {url ? (
        <span className="iii-cloud-deptile-host">
          {url.replace(/^https?:\/\//, '')}
          <NewTabHint />
        </span>
      ) : null}
      <span className="iii-cloud-desc">{servingLine(status, serving, feed, members)}</span>
      {watch}
    </Tile>
  )
  const b = histogram?.buckets ?? []
  const errors = b.reduce((n, x) => n + x.error, 0)
  const warns = b.reduce((n, x) => n + x.warn, 0)
  const days = histogram ? Math.round((b.length * histogram.step_seconds) / 86_400) : 0
  return (
    <Panel className="iii-cloud-panel iii-cloud-depcard" role="region" aria-label={`${envName} deployment`}>
      <PanelHeader className="iii-cloud-panel-head">
        <span>{`${envName} deployment`}</span>
        <button
          type="button"
          className="iii-cloud-linkbtn iii-cloud-headlink"
          onClick={() => go({ at: 'deployments', env: envId })}
        >
          View deployments
          <ArrowRight aria-hidden />
        </button>
      </PanelHeader>
      {going ? (
        <div className="iii-cloud-depgoing">
          <StatePill state={{ label: `#${going.number} In progress`, tone: 'live' }} />
          <span className="iii-cloud-desc">{goingLine}</span>
          <button
            type="button"
            className="iii-cloud-linkbtn iii-cloud-headlink"
            onClick={() => go({ at: 'deploy', env: envId, deploy: going.id })}
          >
            Follow
            <ArrowRight aria-hidden />
          </button>
        </div>
      ) : null}
      <div className="iii-cloud-depcard-body">
        {shot ? (
          <div className="iii-cloud-depshot">
            {shot}
            {tile}
          </div>
        ) : (
          tile
        )}
        <dl className="iii-cloud-depfacts">
          <div>
            <dt>Deployment</dt>
            <dd className="iii-cloud-strong">
              {`#${serving.number} · `}
              <Mono>{sha7(serving.sha)}</Mono>
            </dd>
          </div>
          <div data-wide="">
            <dt>Status</dt>
            <dd>
              <StatePill state={{ label: 'Live', tone: 'ok' }} />
            </dd>
          </div>
          {url || domains.length ? (
            <div data-wide="">
              <dt>Address</dt>
              <dd className="iii-cloud-depfacts-list">
                {url ? (
                  <a className="iii-cloud-link iii-cloud-strong" href={url} target="_blank" rel="noreferrer">
                    {url.replace(/^https?:\/\//, '')}
                    <NewTabHint />
                  </a>
                ) : null}
                {domains.map((d) => {
                  const [word, tone] = DOMAIN[d.status] ?? [d.status === 'active' ? null : d.status, 'warn']
                  return word ? (
                    <span key={d.id} className="iii-cloud-row">
                      <Dot tone={tone} />
                      {d.hostname}
                      <span className="iii-cloud-desc">{word}</span>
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
              </dd>
            </div>
          ) : null}
          <div>
            <dt>Created</dt>
            <dd>{`${when(cloud?.created_at ?? serving.since)} · ${origin.origin}`}</dd>
          </div>
          <div>
            <dt>Duration</dt>
            <dd>{length != null ? lapse(length) : '—'}</dd>
          </div>
          <div>
            <dt>Checked</dt>
            <dd>{origin.checked ? 'On this machine, passed' : 'Not checked here'}</dd>
          </div>
          <div className="iii-cloud-depfacts-wide" data-wide="">
            <dt>Source</dt>
            <dd className="iii-cloud-depfacts-list">
              {branch ? (
                <span className="iii-cloud-row">
                  <GitBranch aria-hidden />
                  {branch}
                </span>
              ) : null}
              <span className="iii-cloud-row iii-cloud-depfacts-commit">
                <GitCommitHorizontal aria-hidden />
                <Mono>{sha7(serving.sha)}</Mono>
                <span className="iii-cloud-depfacts-msg">{serving.message?.split('\n')[0] ?? ''}</span>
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
            </dd>
          </div>
        </dl>
      </div>
      <div className="iii-cloud-depcard-foot">
        <button
          type="button"
          className="iii-cloud-ovlink"
          onClick={() => go({ at: 'logs', env: envId, deploy: serving.id, source: 'worker', level: 'warn' })}
        >
          <Logs aria-hidden />
          Logs
        </button>
        {histogram ? (
          <span className="iii-cloud-desc">
            <span className={errors ? 'iii-cloud-alert-text' : undefined}>{plural(errors, 'error')}</span>
            {` · ${plural(warns, 'warning')}, last ${plural(days, 'day')}`}
          </span>
        ) : null}
        <span className="iii-cloud-grow" />
        {rollback ? (
          <button type="button" className="iii-cloud-ovlink" onClick={() => onRollback(rollback)}>
            <Undo2 aria-hidden />
            {`Roll back to #${rollback.number}`}
          </button>
        ) : null}
      </div>
    </Panel>
  )
}

/** The Deployment card of an environment that has nothing deployed (canvas Ov18). */
export function NotDeployedCard({ env }: { env: { name: string; branch: string; production?: boolean } }) {
  return (
    <SectionCard title="Deployment" flush>
      <div className="iii-cloud-notdeployed">
        <span>Not deployed yet</span>
        <span className="iii-cloud-desc">
          {env.production
            ? `It deploys when a pull request into ${env.branch} is merged.`
            : `The first deployment starts after the check passes. ${env.name} deploys from ${env.branch}.`}
        </span>
      </div>
    </SectionCard>
  )
}

/** The Workers card of an environment that runs nothing yet (canvas Ov18). */
export function NoWorkersCard({ envName }: { envName: string }) {
  return (
    <SectionCard title="Workers" label="No workers yet" flush>
      <p className="iii-cloud-desc iii-cloud-noworkers">{`They show here once ${envName} runs.`}</p>
    </SectionCard>
  )
}

/** The project's other environments, each with its branch and state; opening one is the sidebar's switch. */
export function OtherEnvironments({
  status,
  envId,
  lines,
  go,
}: {
  status: Status
  envId: string
  lines: Record<string, { tone: Tone; text: string }>
  go: (r: Route) => void
}) {
  const others = status.project?.environments.filter((e) => e.id !== envId) ?? []
  const why = newEnvironmentWhy(status)
  // The only environment has no others to list: a new one is the switch's.
  if (!others.length) return null
  return (
    <Panel className="iii-cloud-panel" role="region" aria-label="Other environments">
      <PanelHeader className="iii-cloud-panel-head">
        <span>Other environments</span>
        <button
          type="button"
          className="iii-cloud-ovlink iii-cloud-ovlink-sm"
          disabled={!!why}
          title={why ?? undefined}
          onClick={() => go({ at: 'env', env: envId, newEnv: true })}
        >
          <Plus aria-hidden />
          New environment
        </button>
      </PanelHeader>
      <ul className="iii-cloud-siderows">
        {others.map((e) => (
          <li key={e.id}>
            <button type="button" className="iii-cloud-otherenv" onClick={() => go({ at: 'env', env: e.id })}>
              <Dot tone={lines[e.id]?.tone ?? 'ghost'} />
              <span className="iii-cloud-twolines">
                <span className="iii-cloud-strong">{e.name}</span>
                <span className="iii-cloud-desc">{[e.branch, lines[e.id]?.text].filter(Boolean).join(' · ')}</span>
              </span>
              <ArrowRight aria-hidden />
            </button>
          </li>
        ))}
      </ul>
    </Panel>
  )
}

/** What the environment's address answers, read once per address: the deployment tile's preview. */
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
