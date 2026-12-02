// The environment's overview in iii cloud's console layout (canvas page "Overview, like iii cloud"): the head, the
// deployment that serves, and the project's other environments. The rest of the page reuses its panels.

import { Panel, PanelHeader } from '@iii-dev/console-ui'
import { ArrowRight, GitBranch, GitCommitHorizontal, Logs, Undo2 } from 'lucide-react'
import type { ReactNode } from 'react'
import { servingLine, servingOf } from './EnvOverview'
import { LogsCell, MachinesCell } from './EnvSide'
import { deployOrigin, type Live, lapse, projectName, sha7, type Tone, when } from './model'
import { Dot, Mono, NewTabHint, StatePill } from './parts'
import type { Route } from './route'
import type { CloudDeployment, DeploymentList, LogHistogram, Machines, Members, Status } from './types'

/** The project, its repository and environment with its state, then the console's link and the site's. */
export function OverviewHead({
  status,
  envId,
  live,
  end,
}: {
  status: Status
  envId: string
  live: Live | null
  /** Right of the title, before the links: the refresh. */
  end?: ReactNode
}) {
  const p = status.project
  const env = p?.environments.find((e) => e.id === envId)
  const url = p?.environment?.id === envId ? p.environment.url : null
  if (!p || !env) return null
  return (
    <div className="iii-cloud-ovhead">
      <div className="iii-cloud-ovhead-text">
        <h2 className="iii-cloud-ovtitle">{projectName(status)}</h2>
        <span className="iii-cloud-ovhead-line">
          {/* A project named after its repository says it once. */}
          {p.repository === projectName(status) ? null : <span>{p.repository}</span>}
          <span>{`${env.name} environment`}</span>
          {live ? <StatePill state={live} /> : null}
        </span>
      </div>
      {end}
      {url ? (
        <a className="iii-cloud-ovlink" data-primary="" href={url} target="_blank" rel="noreferrer">
          Visit
          <NewTabHint />
        </a>
      ) : null}
    </div>
  )
}

/**
 * The deployment that serves, as iii cloud's "Production deployment" card: the address on the left, what it is on the
 * right, its machines, logs and the rollback under it. One going on is the Next card's, above.
 */
export function DeploymentCard({
  status,
  envId,
  envName,
  feed,
  members,
  go,
  rollback,
  onRollback,
  histogram,
  machines,
}: {
  status: Status
  envId: string
  envName: string
  feed: DeploymentList | null
  members: Members | null
  go: (r: Route) => void
  /** The deployment a rollback would bring back; null: none can be. */
  rollback: CloudDeployment | null
  onRollback: (d: CloudDeployment) => void
  /** Warnings and errors per few hours: the logs' line under the card. */
  histogram: LogHistogram | null
  machines: Machines | null
}) {
  const serving = servingOf(status, envId, feed?.deployments)
  if (!serving) return null
  const cloud = feed?.deployments.find((d) => d.id === serving.id) ?? null
  const origin = deployOrigin(status, { id: serving.id, type: cloud?.type }, cloud, members)
  const started = cloud?.started_at ?? cloud?.created_at
  const length = started && cloud?.finished_at ? Date.parse(cloud.finished_at) - Date.parse(started) : null
  const url = status.project?.environment?.id === envId ? status.project.environment.url : null
  const Tile = url ? 'a' : 'div'
  const branch = cloud?.commit.branch
  const ready: { label: string; tone: Tone } = { label: 'Ready', tone: 'ok' }
  return (
    <Panel className="iii-cloud-panel iii-cloud-depcard" role="region" aria-label={`${envName} deployment`}>
      <PanelHeader className="iii-cloud-panel-head">
        <span>{`${envName} deployment`}</span>
      </PanelHeader>
      <div className="iii-cloud-depcard-body">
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
        </Tile>
        <dl className="iii-cloud-depfacts">
          <div>
            <dt>Deployment</dt>
            <dd>
              {`#${serving.number} · `}
              <Mono>{sha7(serving.sha)}</Mono>
            </dd>
          </div>
          <div>
            <dt>Status</dt>
            <dd>
              <StatePill state={ready} />
            </dd>
          </div>
          <div>
            <dt>Started</dt>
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
          <div className="iii-cloud-depfacts-wide">
            <dt>Source</dt>
            <dd>
              {branch ? (
                <span className="iii-cloud-row">
                  <GitBranch aria-hidden />
                  {branch}
                </span>
              ) : null}
              <span className="iii-cloud-row">
                <GitCommitHorizontal aria-hidden />
                <Mono>{sha7(serving.sha)}</Mono>
                <span>{serving.message?.split('\n')[0] ?? ''}</span>
              </span>
            </dd>
          </div>
        </dl>
      </div>
      <div className="iii-cloud-depcard-foot">
        <MachinesCell machines={machines} />
        {histogram?.buckets.length ? (
          <LogsCell envId={envId} histogram={histogram} go={go} />
        ) : (
          <button
            type="button"
            className="iii-cloud-ovlink"
            onClick={() => go({ at: 'logs', env: envId, level: 'warn' })}
          >
            <Logs aria-hidden />
            Logs
          </button>
        )}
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

/** The project's other environments, each with its state line; opening one is the sidebar's switch. */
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
  return (
    <Panel className="iii-cloud-panel" role="region" aria-label="Other environments">
      <PanelHeader className="iii-cloud-panel-head">
        <span>Other environments</span>
      </PanelHeader>
      {others.length ? (
        <ul className="iii-cloud-siderows">
          {others.map((e) => (
            <li key={e.id}>
              <button
                type="button"
                className="iii-cloud-siderow iii-cloud-otherenv"
                onClick={() => go({ at: 'env', env: e.id })}
              >
                <Dot tone={lines[e.id]?.tone ?? 'ghost'} />
                <span className="iii-cloud-text">{e.name}</span>
                <span className="iii-cloud-desc iii-cloud-grow">{lines[e.id]?.text || e.branch}</span>
                <ArrowRight aria-hidden />
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="iii-cloud-desc iii-cloud-panel-pad">{`${status.project?.environments.find((e) => e.id === envId)?.name ?? 'This'} is the only environment of ${projectName(status)}.`}</p>
      )}
    </Panel>
  )
}
