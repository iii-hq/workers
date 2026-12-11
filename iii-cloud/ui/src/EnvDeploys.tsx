import type { Host } from '@iii-dev/console-ui'
import { Button, EmptyState, Panel, Skeleton } from '@iii-dev/console-ui'
import { ExternalLink } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { useCloud } from './api'
import { type DeploymentList, StateChip, useBars } from './EnvOverview'
import { FailureCard, failureTitle } from './FailureCard'
import { LOCKED_WHY, useLocked } from './hub'
import { OpenInIde, workspaceDir } from './ide'
import {
  dealtIn,
  deployOrigin,
  deployState,
  envPageUrl,
  isFailedDeploy,
  LIST_SHOWN,
  needsAction,
  plainMessage,
  rollbackTarget,
  servingId,
  servingNumberOf,
  sha7,
  took,
  when,
} from './model'
import { openDeploy } from './openDeploy'
import { Mono, NewTabHint, PlaceTitle } from './parts'
import type { Route } from './route'
import { StageBar } from './StageBar'
import type { CloudDeployment, Deploy, Members, Status, WorkerError } from './types'

const message = (d: Deploy) => d.commit.message?.split('\n')[0]

/** The number of a deployment, by the worker's records and iii cloud's list. */
const numberOf = (s: Status, cloud: DeploymentList | null, id: string | null | undefined) =>
  id
    ? (s.deploys.find((x) => x.id === id)?.number ?? cloud?.deployments.find((x) => x.id === id)?.number ?? null)
    : null

/** What a deployment is called in the list: the commit's message, a failed one its cause, a rollback what it went back to, else its short sha in mono (the number is the first column). */
function titleOf(d: Deploy, back: number | null): ReactNode {
  if (d.type === 'rollback' && back) return `Rolled back to #${back}`
  if (isFailedDeploy(d)) return failureTitle(d)
  return message(d) ?? <Mono>{sha7(d.commit.sha)}</Mono>
}

/**
 * "your agent fixed 2" where the worker's records know the deployment came from a check its agent worked on:
 * the check carries the hand-off (`handoff_id`), and the count is the hand-off's own while it is the one on file.
 */
function agentNote(s: Status, d: Deploy): string | null {
  const check = d.check_id ? s.checks?.find((c) => c.id === d.check_id) : undefined
  if (!check?.handoff_id) return null
  const brief = s.handoff_brief?.handoff_id === check.handoff_id ? s.handoff_brief : null
  const n = brief?.agent_problems.length ?? 0
  return n ? `your agent fixed ${n}` : "with your agent's fixes"
}

/** The one line under a deployment: when, who and from where, whether it was checked, and what the records add. */
export function deployMeta(s: Status, d: Deploy, cloud: DeploymentList | null, members: Members | null): string {
  const o = deployOrigin(
    s,
    d,
    cloud?.deployments.find((x) => x.id === d.id),
    members,
  )
  const note = agentNote(s, d)
  const again = cloud?.deployments.find((x) => x.rollback_of === d.id)
  // A rollback built nothing: that says more than whether anyone checked it.
  const origin =
    d.type === 'rollback'
      ? `${o.origin} · nothing built`
      : again
        ? o.origin
        : // "not checked" is said once, in how the environment deploys; a checked one says so.
          `${o.origin}${o.checked ? ` · checked${note ? `, ${note}` : ''}` : ''}`
  const replaced =
    d.outcome === 'canceled' && d.replaced_by
      ? `#${s.deploys.find((x) => x.id === d.replaced_by)?.number ?? sha7(d.replaced_by)} replaced it before approval`
      : null
  return [`${when(d.created_at)} · ${origin}`, replaced, again ? `live again as #${again.number}` : null]
    .filter(Boolean)
    .join(' · ')
}

/** The members of the team, read only when someone else started one of the deployments. */
export function useMembers(host: Host, status: Status, cloud: DeploymentList | null) {
  const me = status.connection.user?.id
  const other = !!cloud?.deployments.some((d) => d.triggered_by.user_id && d.triggered_by.user_id !== me)
  return useCloud<Members>(host, status, null, other ? '/members' : null).data
}

/** A row of the list: iii cloud's deployment and/or this machine's record of it (a record adds the stages and the way in). */
type Row = { id: string; number: number; at: string; local?: Deploy; cloud?: CloudDeployment }

/** iii cloud's deployments of the environment, with this machine's records merged in where they add something. */
function rowsOf(mine: Deploy[], cloud: DeploymentList | null): Row[] {
  const rows = new Map<string, Row>()
  for (const c of cloud?.deployments ?? []) rows.set(c.id, { id: c.id, number: c.number, at: c.created_at, cloud: c })
  for (const d of mine) rows.set(d.id, { ...rows.get(d.id), id: d.id, number: d.number, at: d.created_at, local: d })
  return [...rows.values()].sort((x, y) => y.number - x.number)
}

/** The one line under a deployment iii cloud lists that this machine has no record of. */
function cloudMeta(s: Status, c: CloudDeployment, members: Members | null): string {
  const o = deployOrigin(s, c, c, members)
  return `${when(c.created_at)} · ${o.origin}`
}

/** What a cloud-only deployment is called: a rollback what it went back to, else its commit's message, else its sha. */
function cloudTitle(c: CloudDeployment, back: number | null): ReactNode {
  if (c.type === 'rollback' && back) return `Rolled back to #${back}`
  return c.commit.message?.split('\n')[0] || <Mono>{sha7(c.commit.sha)}</Mono>
}

/** Deployments: one row per deployment, as every other place reads it; the record of one opens from its row. */
export function Deployments({
  host,
  status,
  envId,
  cloud,
  failed = false,
  retry,
  go,
  onRollback,
}: {
  host: Host
  status: Status
  envId: string
  cloud: DeploymentList | null
  /** iii cloud's list could not be read: the rows are this machine's alone, and the place says so. */
  failed?: WorkerError | boolean
  /** Reads iii cloud's list again (the failed list's Try again). */
  retry?: () => void
  go: (r: Route) => void
  /** Rolling back is the person's action, on this page: the dialog that asks. Without it the list has no way back. */
  onRollback?: (to: CloudDeployment) => void
}) {
  // iii cloud's list with this machine's records merged in, newest first: the first ones, then 20 more at a time.
  const [shown, setShown] = useState(LIST_SHOWN)
  const mine = status.deploys.filter((d) => d.environment_id === envId)
  const all = rowsOf(mine, cloud)
  const deploys = all.slice(0, shown)
  const rest = all.length - deploys.length
  const reading = !cloud && !failed && all.length === 0
  const members = useMembers(host, status, cloud)
  const locked = useLocked(host, status)
  const bars = useBars(status, envId)
  const target = onRollback ? rollbackTarget(cloud?.deployments) : null
  const live = servingId(status, envId, cloud?.deployments)
  const envName = status.project?.environments.find((e) => e.id === envId)?.name
  const env = envName ?? 'this environment'
  const url = envPageUrl(status, 'deployments', envName)
  // Canvas Ov6: the place's title row, then the table with its column heads, then what the bars mean and more.
  return (
    <>
      <PlaceTitle className="iii-cloud-placetitle" title="Deployments" line={`${env}'s deployments, newest first`}>
        {url ? (
          <a className="iii-cloud-ovlink" href={url} target="_blank" rel="noreferrer">
            All, with their logs, in iii cloud
            <ExternalLink aria-hidden />
            <NewTabHint />
          </a>
        ) : null}
      </PlaceTitle>
      <Panel className="iii-cloud-panel iii-cloud-deptable" role="region" aria-label="Deployments">
        {reading ? (
          <Skeleton className="iii-cloud-skeleton-row" />
        ) : deploys.length === 0 && failed ? (
          // An unread list is not an empty one: never "No deployments yet" over "didn't answer".
          <EmptyState
            compact
            title={`${env}'s deployments couldn't be read`}
            description={typeof failed === 'object' ? plainMessage(failed) : "iii cloud didn't answer."}
            action={retry ? { label: 'Try again', onClick: retry } : undefined}
          />
        ) : deploys.length === 0 ? (
          <EmptyState
            compact
            title={`No deployments of ${env} yet`}
            description="The first one appears in this list as soon as it starts."
          />
        ) : (
          <>
            <div className="iii-cloud-dep iii-cloud-dephead" aria-hidden="true">
              <span>#</span>
              <span>State</span>
              <span>What and who</span>
              <span>Stages</span>
              <span>Took</span>
              <span />
            </div>
            <ul className="iii-cloud-deps">
              {deploys.map((r) => {
                const d = r.local
                const c = r.cloud
                const state = d ? deployState(d, live) : deployState(c as CloudDeployment, live)
                const going = !!d && d.outcome === 'running' && !needsAction(d)
                const strong = going || state.label === 'Live'
                const rollback = target?.id === r.id
                const back = numberOf(status, cloud, c?.rollback_of)
                const parts = d ? bars.parts(d) : c ? bars.cloudParts(c) : []
                const length =
                  !d && c?.finished_at ? took(Date.parse(c.finished_at) - Date.parse(c.started_at ?? c.created_at)) : ''
                return (
                  <li
                    key={r.id}
                    className="iii-cloud-dep"
                    data-going={going || undefined}
                    data-live={state.label === 'Live' || undefined}
                    data-past={!strong || undefined}
                  >
                    <span className="iii-cloud-mono iii-cloud-dnum">#{r.number}</span>
                    <StateChip live={state} />
                    <span className="iii-cloud-dep-text">
                      <span className="iii-cloud-dep-title">
                        <span className="iii-cloud-dep-num">#{r.number} · </span>
                        {d ? titleOf(d, back) : cloudTitle(c as CloudDeployment, back)}
                      </span>
                      <span className="iii-cloud-desc">
                        {d ? deployMeta(status, d, cloud, members) : cloudMeta(status, c as CloudDeployment, members)}
                      </span>
                    </span>
                    {parts.length ? (
                      <span className="iii-cloud-dep-bar">
                        <StageBar
                          parts={parts}
                          scaleMs={bars.scaleMs}
                          size="row"
                          past={!strong}
                          label={`Stages of deployment #${r.number}`}
                        />
                      </span>
                    ) : (
                      <span className="iii-cloud-dep-bar" />
                    )}
                    <span className="iii-cloud-mono iii-cloud-dep-time">{d ? dealtIn(d, bars.now) : length}</span>
                    <span className="iii-cloud-dep-acts">
                      {going && d ? (
                        <button
                          type="button"
                          className="iii-cloud-linkbtn"
                          aria-label={`Follow deployment #${r.number}`}
                          onClick={() => go(openDeploy(d))}
                        >
                          Follow
                        </button>
                      ) : d ? (
                        <button
                          type="button"
                          className="iii-cloud-linkbtn"
                          aria-label={`Open deployment #${r.number}`}
                          // A deployment iii cloud holds waits for the person's Confirm, on the Deploy screen.
                          onClick={() => go(openDeploy(d))}
                        >
                          Open
                        </button>
                      ) : url ? (
                        <a
                          className="iii-cloud-linkbtn"
                          href={envPageUrl(status, `deployments/${r.number}`, envName) ?? url}
                          target="_blank"
                          rel="noreferrer"
                          aria-label={`Open deployment #${r.number} in iii cloud`}
                        >
                          In iii cloud
                          <NewTabHint />
                        </a>
                      ) : null}
                      {rollback && target ? (
                        <button
                          type="button"
                          className="iii-cloud-linkbtn"
                          aria-label={`Roll back to #${r.number}`}
                          disabled={locked}
                          onClick={() => onRollback?.(target)}
                        >
                          Roll back
                        </button>
                      ) : null}
                    </span>
                  </li>
                )
              })}
            </ul>
          </>
        )}
        {failed ? (
          <p className="iii-cloud-desc iii-cloud-depfoot" role="status">
            {`${typeof failed === 'object' ? plainMessage(failed) : "iii cloud didn't answer."} Only the deployments this machine made are listed. Refresh tries again.`}
          </p>
        ) : null}
        {locked && onRollback ? (
          <p className="iii-cloud-desc iii-cloud-depfoot" role="status">
            {LOCKED_WHY}
          </p>
        ) : null}
        {deploys.length ? (
          <div className="iii-cloud-depfoot">
            <span className="iii-cloud-grow iii-cloud-barscap">
              {deploys.some((r) => (r.local ? bars.parts(r.local).length : r.cloud?.stages?.length))
                ? "Bars: each deploy's stages, to one scale."
                : ''}
            </span>
            {rest > 0 ? (
              <Button variant="secondary" size="sm" onClick={() => setShown(shown + 20)}>
                {`Show ${Math.min(20, rest)} more`}
              </Button>
            ) : null}
          </div>
        ) : null}
      </Panel>
    </>
  )
}

/** The headline of a deployment that did not fail. */
function headline(d: Deploy, live: string | null): string {
  const said = message(d)
  if (said) return said
  const how =
    d.id === live
      ? 'is live'
      : d.status === 'gone'
        ? 'no longer exists'
        : needsAction(d)
          ? 'needs your action'
          : d.outcome === 'running'
            ? 'is deploying'
            : d.outcome === 'canceled'
              ? 'was canceled'
              : 'was replaced'
  return `Deployment #${d.number} ${how}`
}

/** A deployment's record: the facts every other place tells the same way, and for a failed one where it stopped. */
export function DeploymentRecord({
  host,
  status,
  envId,
  deployId,
  narrow,
  go,
}: {
  host: Host
  status: Status
  envId: string
  deployId: string
  narrow: boolean
  go: (r: Route) => void
}) {
  const feed = useCloud<DeploymentList>(host, status, envId, '/deployments').data
  const members = useMembers(host, status, feed)
  const d = status.deploys.find((x) => x.id === deployId && x.environment_id === envId)
  const env = status.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'
  if (!d) {
    return (
      <EmptyState
        title="Deployment not found"
        description={`It is not among the latest 20 deployments of ${env}.`}
        action={{ label: `Back to ${env}`, onClick: () => go({ at: 'env', env: envId }) }}
      />
    )
  }
  const live = servingId(status, envId, feed?.deployments)
  const servingNumber = servingNumberOf(status, envId, feed)
  const o = deployOrigin(
    status,
    d,
    feed?.deployments.find((x) => x.id === d.id),
    members,
  )
  const failed = isFailedDeploy(d)
  const rows: [string, ReactNode][] = [
    [
      'Commit',
      <>
        <Mono>{sha7(d.commit.sha)}</Mono> {message(d) ?? ''}{' '}
        <OpenInIde
          host={host}
          context={
            workspaceDir(status) ? { type: 'commit', cwd: workspaceDir(status) as string, sha: d.commit.sha } : null
          }
          what={`commit ${sha7(d.commit.sha)}`}
        />
      </>,
    ],
    ['Started', `${when(d.created_at)} · ${o.origin}`],
    ['Checked first', o.checked ? 'Yes, before it was deployed.' : 'No.'],
  ]
  const cells = (
    <dl className="iii-cloud-cells">
      {rows.map(([k, v]) => (
        <div key={k} className="iii-cloud-cell">
          <dt className="iii-cloud-cell-label">{k}</dt>
          <dd className="iii-cloud-cell-value">{v}</dd>
        </div>
      ))}
    </dl>
  )
  if (failed) {
    return (
      <FailureCard
        host={host}
        status={status}
        deploy={d}
        servingNumber={servingNumber}
        narrow={narrow}
        go={go}
        origin={o}
      />
    )
  }
  return (
    <div className="iii-cloud-failure">
      <div className="iii-cloud-rec-head">
        <div className="iii-cloud-rec-title">
          <h2 className="iii-cloud-h">{headline(d, live)}</h2>
          <p className="iii-cloud-desc">{`Deployment #${d.number} of ${env}`}</p>
        </div>
      </div>
      {cells}
      {d.outcome === 'running' ? (
        // Following it, or approving it when iii cloud holds it, happens on the deploy screen.
        <div>
          <Button variant="secondary" onClick={() => go(openDeploy(d))}>
            Open the deploy screen
          </Button>
        </div>
      ) : null}
      <p className="iii-cloud-desc">
        <button
          type="button"
          className="iii-cloud-linkbtn"
          onClick={() => go({ at: 'logs', env: envId, deploy: d.id })}
        >
          {`Open #${d.number}'s lines in Logs`}
        </button>
        {' · '}
        <a className="iii-cloud-link" href={d.console_url} target="_blank" rel="noreferrer">
          Full log in iii cloud
          <NewTabHint />
        </a>
      </p>
    </div>
  )
}
