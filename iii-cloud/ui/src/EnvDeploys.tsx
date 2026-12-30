import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  EmptyState,
  Eyebrow,
  Skeleton,
} from '@iii-dev/console-ui'
import { Bot, Ellipsis, ExternalLink, RotateCw } from '@iii-workers/icons'
import { Fragment, type ReactNode, useState } from 'react'
import { useCloud } from './api'
import * as cl from './cloud'
import { useDeploymentStats } from './cloudData'
import { type DeploymentList, useBars } from './EnvOverview'
import { FailureCard, FailurePeek, FixButton, failureTitle } from './FailureCard'
import { LOCKED_WHY, useLocked } from './hub'
import { OpenInIde, workspaceDir } from './ide'
import {
  ago,
  barTotal,
  dealtIn,
  defaultBranch,
  deployOrigin,
  deployState,
  envPageUrl,
  failedStage,
  isFailedDeploy,
  LIST_SHOWN,
  needsAction,
  type Origin,
  ownBranch,
  percent,
  plainMessage,
  refPath,
  rollbackTarget,
  servingId,
  servingNumberOf,
  sha7,
  stageRows,
  stageTone,
  took,
  when,
} from './model'
import { openDeploy } from './openDeploy'
import { Mono, NewTabHint, Notice } from './parts'
import { RetryDialog } from './RetryDialog'
import type { Route } from './route'
import type { CloudDeployment, Deploy, DeploymentStats, Members, Status, WorkerError } from './types'

const message = (d: Deploy) => d.commit.message?.split('\n')[0]

/** The number of a deployment, by the worker's records and iii cloud's list. */
const numberOf = (s: Status, cloud: DeploymentList | null, id: string | null | undefined) =>
  id
    ? (s.deploys.find((x) => x.id === id)?.number ?? cloud?.deployments.find((x) => x.id === id)?.number ?? null)
    : null

/** What a deployment is called in the list: the commit's message (a failed one says its cause on a line under it), a rollback what it went back to, else its short sha in mono (the number is the first column). */
function titleOf(d: Deploy, back: number | null): ReactNode {
  if (d.type === 'rollback' && back) return `Rolled back to #${back}`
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

/** What a cloud-only deployment is called: a rollback what it went back to, else its commit's message, else its sha. */
function cloudTitle(c: CloudDeployment, back: number | null): ReactNode {
  if (c.type === 'rollback' && back) return `Rolled back to #${back}`
  return c.commit?.message?.split('\n')[0] || <Mono>{sha7(c.commit?.sha)}</Mono>
}

/** The filter tabs' kinds: where a row counts. */
type Kind = 'ready' | 'failed' | 'canceled' | 'needs' | 'running'
const kindOf = (r: Row): Kind => {
  const d = r.local
  if (d) {
    if (needsAction(d)) return 'needs'
    if (isFailedDeploy(d)) return 'failed'
    return d.outcome === 'ready' ? 'ready' : d.outcome === 'running' ? 'running' : 'canceled'
  }
  const s = (r.cloud as CloudDeployment).status
  return s === 'needs_action'
    ? 'needs'
    : s === 'failed'
      ? 'failed'
      : s === 'ready'
        ? 'ready'
        : s === 'canceled' || s === 'replaced'
          ? 'canceled'
          : 'running'
}

const TONE: Record<string, cl.CloudTone> = { ok: 'ok', live: 'info', alert: 'alert', warn: 'warn' }
const toneOf = (t: string): cl.CloudTone => TONE[t] ?? 'idle'

/** Where a deployment came from, in the cloud's words, and whether this machine checked it. */
function sourceOf(o: Origin, type: string, branch: string | undefined, note: string | null): [string, string] {
  const head =
    o.from === 'push'
      ? `Push${branch ? ` to ${branch}` : ''}`
      : o.from === 'machine'
        ? 'This machine'
        : o.from === 'merge'
          ? `Merge of #${o.pr}`
          : 'iii cloud console'
  return [
    head,
    type === 'rollback' ? 'nothing built' : o.checked ? `checked here${note ? `, ${note}` : ''}` : 'not checked here',
  ]
}

/** A day's heading: "Today · Dec 14", "Wed · Dec 2". */
function dayLabel(iso: string): string {
  const d = new Date(iso)
  const md = d.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })
  const wd =
    d.toDateString() === new Date().toDateString() ? 'Today' : d.toLocaleDateString('en-US', { weekday: 'short' })
  return `${wd} · ${md}`
}

const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'}`
const sum = (c: DeploymentStats['counts']) => Object.values(c).reduce((a, b) => a + b, 0)
const STAGE_WORD: Record<string, string> = {
  validation: 'Plan',
  build: 'Build',
  resources: 'Resources',
  config_secrets: 'Config and secrets',
  workers: 'Workers',
  routes_tls: 'Address',
}

/** The stages of a row as dots: the record's, else iii cloud's list's. */
function pipsOf(r: Row): { tone: cl.CloudTone; title: string }[] {
  if (r.local)
    return stageRows(r.local)
      .filter((x) => x.key !== 'release')
      .map((x) => ({ tone: x.tone === 'edge' ? 'idle' : toneOf(x.tone), title: x.short }))
  return (r.cloud?.stages ?? []).map((s) => ({
    tone: stageTone(s.status) === 'edge' ? 'idle' : toneOf(stageTone(s.status)),
    title: s.name,
  }))
}

/** The numbers over the list: deployments of the week, success, the median, what this machine checked, what is current. */
function Kpis({
  host,
  status,
  envId,
  rows,
  live,
}: {
  host: Host
  status: Status
  envId: string
  rows: Row[]
  live: Row | undefined
}) {
  const stats = useDeploymentStats(host, status, envId).data
  const mine = rows.filter((r) => r.local && Date.parse(r.at) >= Date.now() - 7 * 86_400_000)
  const checked = mine.filter((r) => r.local?.checked_ready).length
  const done = stats ? stats.summary.counts.ready + stats.summary.counts.failed : 0
  const worst = stats
    ? (Object.entries(stats.summary.failed_at).sort((a, b) => b[1] - a[1])[0] as [string, number])
    : null
  const prev = live ? rows.find((r) => r.number < live.number && kindOf(r) === 'ready') : undefined
  const since = live?.cloud?.finished_at ?? live?.local?.finished_at ?? live?.at
  const days = stats?.days ?? []
  const top = [...days].sort((a, b) => sum(b.counts) - sum(a.counts))[0]
  const busiest = top
    ? `${new Date(`${top.date}T12:00:00`).toLocaleDateString('en-US', { weekday: 'short', month: 'short', day: 'numeric' })} (${sum(top.counts)})`
    : null
  return (
    <cl.KpiStrip label="Deployments in numbers">
      {stats ? (
        <>
          <cl.Kpi
            label="Deployments · 7 days"
            value={sum(stats.counts)}
            unit={`${(sum(stats.counts) / 7).toFixed(1)} a day`}
            sub={busiest ? `busiest day ${busiest}` : undefined}
            chart={
              days.length ? (
                <cl.Bars
                  values={days.map((d) => sum(d.counts))}
                  alert={days.flatMap((d, i) => (d.counts.failed ? [i] : []))}
                  label="Deployments per day"
                />
              ) : undefined
            }
          />
          <cl.Kpi
            label="Success rate"
            value={done ? percent((stats.summary.counts.ready / done) * 100) : 'None yet'}
            unit={done ? `${stats.summary.counts.ready} of ${done}` : undefined}
            tone={stats.summary.counts.failed ? 'alert' : undefined}
            sub={
              stats.summary.counts.failed
                ? `${stats.summary.counts.failed} failed${worst?.[1] ? ` · mostly at ${STAGE_WORD[worst[0]] ?? worst[0]}` : ''}`
                : 'none failed'
            }
          />
          <cl.Kpi
            label="Median duration"
            value={stats.summary.duration ? took(stats.summary.duration.median_seconds * 1000) : 'None yet'}
            sub={stats.summary.duration ? `p90 ${took(stats.summary.duration.p90_seconds * 1000)}` : undefined}
          />
        </>
      ) : null}
      {mine.length ? (
        <cl.Kpi
          label="Checked here"
          value={checked}
          unit={`of ${mine.length}`}
          sub={checked === mine.length ? 'all of them checked first' : `${mine.length - checked} not checked first`}
        />
      ) : null}
      {live ? (
        <cl.Kpi
          label="Current"
          value={`#${live.number}`}
          unit={since ? `for ${ago(since).replace(' ago', '')}` : undefined}
          sub={prev ? `previous live: #${prev.number}` : undefined}
        />
      ) : null}
    </cl.KpiStrip>
  )
}

/** Deployments (the cloud's list): a notice for what needs the person, the numbers, filters, rows by day, a failed row's peek. */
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
  const [kind, setKind] = useState<Kind | 'all'>('all')
  const [source, setSource] = useState('any')
  const [by, setBy] = useState('any')
  // undefined: the newest failed one, when it is the newest of all; null: none; else the row opened.
  const [opened, setOpened] = useState<string | null | undefined>(undefined)
  const [retrying, setRetrying] = useState<Deploy | null>(null)
  const mine = status.deploys.filter((d) => d.environment_id === envId)
  const all = rowsOf(mine, cloud)
  const reading = !cloud && !failed && all.length === 0
  const members = useMembers(host, status, cloud)
  const locked = useLocked(host, status)
  const bars = useBars(status, envId)
  const target = onRollback ? rollbackTarget(cloud?.deployments) : null
  const liveId = servingId(status, envId, cloud?.deployments)
  const live = all.find((r) => r.id === liveId)
  const envName = status.project?.environments.find((e) => e.id === envId)?.name
  const env = envName ?? 'this environment'
  const url = envPageUrl(status, 'deployments', envName)
  const info = new Map(
    all.map((r) => {
      const o = deployOrigin(status, { id: r.id, type: (r.local ?? r.cloud)?.type ?? '' }, r.cloud, members)
      return [r.id, { o, kind: kindOf(r) }] as const
    }),
  )
  const sources = [...new Set(all.map((r) => (info.get(r.id) as { o: Origin }).o.from))]
  const people = new Map(
    all.flatMap((r) => {
      const { who, by } = (info.get(r.id) as { o: Origin }).o
      return who && by ? [[who, by] as const] : []
    }),
  )
  // Two with the same words are "a teammate" and "a teammate (2)", here and in the rows. In the order of their ids, not
  // of their deployments, so another deployment by someone in the list moves nobody.
  const said = new Map<string, number>()
  const nameOfWho = new Map(
    [...people]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([who, name]) => {
        const nth = (said.get(name) ?? 0) + 1
        said.set(name, nth)
        return [who, nth > 1 ? `${name} (${nth})` : name] as const
      }),
  )
  const count = (k: Kind) => all.filter((r) => info.get(r.id)?.kind === k).length
  const rows = all.filter(
    (r) =>
      (kind === 'all' || info.get(r.id)?.kind === kind) &&
      (source === 'any' || info.get(r.id)?.o.from === source) &&
      (by === 'any' || info.get(r.id)?.o.who === by),
  )
  const deploys = rows.slice(0, shown)
  const rest = rows.length - deploys.length
  const newest = all[0]
  const head = newest?.local && info.get(newest.id)?.kind === 'failed' ? newest.local : null
  // The one iii cloud holds, even when only its list knows it: Review plan reads it from iii cloud.
  const held = all.find((r) => info.get(r.id)?.kind === 'needs')
  const reviewOf = (r: Row): Route =>
    r.local ? openDeploy(r.local) : { at: 'deploy', env: envId, deploy: r.id, review: true }
  const open = opened === undefined ? (head?.id ?? null) : opened
  const maxMs = Math.max(
    1,
    ...deploys.map((r) => (r.local ? barTotal(bars.parts(r.local)) : r.cloud ? barTotal(bars.cloudParts(r.cloud)) : 0)),
  )
  const servingNumber = live?.number ?? null
  const rollbackTo = (size?: 'sm') =>
    target ? (
      <Button variant="secondary" size={size} disabled={locked} onClick={() => onRollback?.(target)}>
        <RotateCw size={16} aria-hidden />
        {`Roll back to #${target.number}`}
      </Button>
    ) : null
  const inCloud = url ? (
    <Button asChild variant="secondary">
      <a href={url} target="_blank" rel="noreferrer">
        <ExternalLink size={16} aria-hidden />
        Open in iii cloud
        <NewTabHint />
      </a>
    </Button>
  ) : null
  const groups: { day: string; rows: Row[] }[] = []
  for (const r of deploys) {
    const day = new Date(r.at).toDateString()
    if (groups.at(-1)?.day === day) groups.at(-1)?.rows.push(r)
    else groups.push({ day, rows: [r] })
  }
  const project = status.project?.cloud_project?.name
  const github = status.project?.repository ? `https://github.com/${status.project.repository}` : null
  // Its deploys go to a branch of its own, so their commits are not in a `git log` of the default one: say where.
  const branch = status.project?.environments.find((e) => e.id === envId)?.branch
  const main = defaultBranch(status)
  const apart = envName && branch === ownBranch(envName) && main && main !== branch ? main : null
  return (
    <>
      <cl.PageHead
        eyebrow={[project, envName].filter(Boolean).join(' · ')}
        title="Deployments"
        sub={
          apart ? (
            <>
              {env} deploys from its own branch, <Mono>{branch}</Mono>, not from <Mono>{apart}</Mono>.
              {github ? (
                <>
                  {' '}
                  <a
                    className="iii-cloud-link"
                    href={`${github}/compare/${refPath(apart)}...${refPath(branch ?? '')}`}
                    target="_blank"
                    rel="noreferrer"
                  >
                    See what {apart} doesn't have
                    <NewTabHint />
                  </a>
                </>
              ) : null}
            </>
          ) : undefined
        }
        actions={inCloud}
      />
      {head ? (
        <Notice
          className="iii-cloud-dnotice"
          variant="alert"
          headline={`#${head.number} failed at ${failedStage(head)}`}
          detail={`${failureTitle(head)}${servingNumber ? ` · #${servingNumber} is still live` : ''}`}
          action={
            <span className="iii-cloud-dnotice-acts">
              <FixButton
                host={host}
                status={status}
                deploy={head}
                go={go}
                note={false}
                variant="secondary"
                size="sm"
                icon={<Bot size={16} aria-hidden />}
                label="Ask your agent to fix it"
              />
              {rollbackTo('sm')}
            </span>
          }
        />
      ) : held ? (
        <Notice
          className="iii-cloud-dnotice"
          variant="warn"
          headline={`#${held.number} waits for you`}
          detail="iii cloud holds it until you approve what its plan creates. Review the plan to approve or cancel it."
          action={
            <Button
              variant="secondary"
              size="sm"
              aria-label={`Open deployment #${held.number}`}
              onClick={() => go(reviewOf(held))}
            >
              Review
            </Button>
          }
        />
      ) : null}
      {all.length ? <Kpis host={host} status={status} envId={envId} rows={all} live={live} /> : null}
      {all.length ? (
        <div className="iii-cloud-dfilters">
          <cl.FilterTabs
            label="Status"
            variant="line"
            value={kind}
            onChange={(k) => {
              setKind(k)
              setShown(LIST_SHOWN)
            }}
            options={[
              { value: 'all', label: 'All', count: all.length },
              { value: 'ready', label: 'Ready', count: count('ready') },
              { value: 'failed', label: 'Failed', count: count('failed') },
              { value: 'canceled', label: 'Canceled & replaced', count: count('canceled') },
              {
                value: 'needs',
                label: 'Needs your action',
                count: count('needs'),
                tone: count('needs') ? 'warn' : undefined,
              },
            ]}
          />
          <span className="iii-cloud-dfilters-sel">
            <cl.FilterSelect
              label="Source"
              value={source}
              on={source !== 'any'}
              onChange={setSource}
              options={[{ value: 'any', label: 'Any' }, ...sources.map((s) => ({ value: s, label: SOURCE_WORD[s] }))]}
            />
            <cl.FilterSelect
              label="Started by"
              value={by}
              on={by !== 'any'}
              onChange={setBy}
              options={[
                { value: 'any', label: 'Anyone' },
                ...[...people.keys()].map((value) => ({ value, label: nameOfWho.get(value) ?? value })),
              ]}
            />
          </span>
        </div>
      ) : null}
      <cl.Panel
        flush
        role="region"
        aria-label="Deployments"
        foot={
          failed || (locked && onRollback) || deploys.length ? (
            <>
              {failed ? (
                <span role="status">
                  {`${typeof failed === 'object' ? plainMessage(failed) : "iii cloud didn't answer."} Only the deployments this machine made are listed. Refresh tries again.`}
                </span>
              ) : null}
              {locked && onRollback ? <span role="status">{LOCKED_WHY}</span> : null}
              {deploys.length ? (
                <>
                  <span className="iii-cloud-grow">{`Showing ${deploys.length} of ${rows.length} · iii cloud keeps the last 90 days`}</span>
                  {rest > 0 ? (
                    <Button variant="secondary" size="sm" onClick={() => setShown(shown + 20)}>
                      {`Show ${Math.min(20, rest)} more`}
                    </Button>
                  ) : null}
                </>
              ) : null}
            </>
          ) : undefined
        }
      >
        {reading ? (
          // The list's own shape: a row per deployment, number, commit and time.
          <div className="iii-cloud-depskel" aria-busy>
            {[0, 1, 2, 3, 4, 5].map((i) => (
              <div key={i} className="iii-cloud-depskel-row">
                <Skeleton className="iii-cloud-depskel-n" />
                <Skeleton className="iii-cloud-depskel-w" />
                <Skeleton className="iii-cloud-depskel-t" />
              </div>
            ))}
          </div>
        ) : all.length === 0 && failed ? (
          // An unread list is not an empty one: never "No deployments yet" over "didn't answer".
          <EmptyState
            compact
            title={`${env}'s deployments couldn't be read`}
            description={typeof failed === 'object' ? plainMessage(failed) : "iii cloud didn't answer."}
            action={retry ? { label: 'Try again', onClick: retry } : undefined}
          />
        ) : all.length === 0 ? (
          <EmptyState
            compact
            title={`No deployments of ${env} yet`}
            description="The first one appears in this list as soon as it starts."
          />
        ) : rows.length === 0 ? (
          <EmptyState
            compact
            title="No deployment matches these filters"
            description="Clear a filter to see the rest."
          />
        ) : (
          <>
            <div className="iii-cloud-dep-row iii-cloud-dephead" aria-hidden="true">
              {['#', 'Status', 'Commit', 'Source', 'Duration', 'Stages', 'Started', 'Actions'].map((h, i) => (
                <Eyebrow key={i}>{h}</Eyebrow>
              ))}
            </div>
            <ul className="iii-cloud-deps">
              {groups.map((g) => {
                const bad = g.rows.filter((r) => info.get(r.id)?.kind === 'failed').length
                return (
                  <Fragment key={g.day}>
                    <li className="iii-cloud-dday">
                      <Eyebrow>{dayLabel(g.rows[0].at)}</Eyebrow>
                      <Eyebrow>{`${plural(g.rows.length, 'deployment')}${bad ? ` · ${bad} failed` : ''}`}</Eyebrow>
                    </li>
                    {g.rows.map((r) => {
                      const d = r.local
                      const c = r.cloud
                      const i = info.get(r.id) as { o: Origin; kind: Kind }
                      const state = d ? deployState(d, liveId) : deployState(c as CloudDeployment, liveId)
                      const going = !!d && d.outcome === 'running' && !needsAction(d)
                      const isLive = state.label === 'Live'
                      const rollback = target?.id === r.id
                      const back = numberOf(status, cloud, c?.rollback_of)
                      const parts = d ? bars.parts(d) : c ? bars.cloudParts(c) : []
                      const ms = barTotal(parts)
                      const bad = i.kind === 'failed'
                      const peek = bad && !!d && open === r.id
                      const [from, checked] = sourceOf(
                        i.o,
                        (d ?? (c as CloudDeployment)).type,
                        c?.commit?.branch ?? undefined,
                        d ? agentNote(status, d) : null,
                      )
                      const length =
                        !d && c?.finished_at
                          ? took(Date.parse(c.finished_at) - Date.parse(c.started_at ?? c.created_at))
                          : ''
                      const pips = pipsOf(r)
                      const title = d ? titleOf(d, back) : cloudTitle(c as CloudDeployment, back)
                      const full = (d ?? (c as CloudDeployment)).commit?.sha
                      const sha = sha7(full)
                      const sub = bad && d ? failureTitle(d) : null
                      const replaced =
                        d?.outcome === 'canceled' && d.replaced_by
                          ? `#${status.deploys.find((x) => x.id === d.replaced_by)?.number ?? sha7(d.replaced_by)} replaced it before approval`
                          : cloud?.deployments.find((x) => x.rollback_of === r.id)
                            ? `live again as #${cloud?.deployments.find((x) => x.rollback_of === r.id)?.number}`
                            : null
                      return (
                        <li
                          key={r.id}
                          className="iii-cloud-dep"
                          data-going={going || undefined}
                          data-live={isLive || undefined}
                          data-open={peek || undefined}
                          data-bad={bad || undefined}
                        >
                          <div className="iii-cloud-dep-row">
                            <span className="iii-cloud-mono iii-cloud-dnum">#{r.number}</span>
                            <span className="iii-cloud-dstate" data-chip>
                              <span className="iii-cloud-dstate-word">
                                <cl.Dot tone={toneOf(state.tone)} ring={state.tone === 'ghost'} />
                                {state.label}
                              </span>
                              {isLive ? <cl.Stamp>Current</cl.Stamp> : null}
                            </span>
                            <span className="iii-cloud-dep-text">
                              <span className="iii-cloud-dep-title">
                                <span className="iii-cloud-dep-num">#{r.number} · </span>
                                {title}
                              </span>
                              <span className="iii-cloud-desc">
                                <Mono>
                                  {github && full ? (
                                    <a
                                      className="iii-cloud-link"
                                      href={`${github}/commit/${full}`}
                                      target="_blank"
                                      rel="noreferrer"
                                    >
                                      {sha}
                                      <NewTabHint />
                                    </a>
                                  ) : (
                                    sha
                                  )}
                                  {c?.commit?.branch ? ` · ${c.commit.branch}` : ''}
                                </Mono>
                              </span>
                              {sub ? <span className="iii-cloud-dep-fail">{sub}</span> : null}
                              {replaced ? <span className="iii-cloud-desc">{replaced}</span> : null}
                            </span>
                            <span className="iii-cloud-dep-src">
                              <span>{from}</span>
                              <span className="iii-cloud-desc">{checked}</span>
                            </span>
                            <span className="iii-cloud-dep-dur">
                              <span className="iii-cloud-mono iii-cloud-dep-time" data-tone={bad ? 'alert' : undefined}>
                                {d ? dealtIn(d, bars.now) : length}
                              </span>
                              {ms ? (
                                <span className="iii-cloud-meter" data-tone={bad ? 'alert' : undefined} aria-hidden>
                                  <span style={{ width: `${Math.max(4, Math.round((ms / maxMs) * 100))}%` }} />
                                </span>
                              ) : null}
                            </span>
                            <span className="iii-cloud-dep-pips">
                              {pips.length ? (
                                <cl.Pips items={pips} label={`Stages of deployment #${r.number}`} />
                              ) : null}
                            </span>
                            <span className="iii-cloud-dep-who">
                              <span className="iii-cloud-dep-avatar" aria-hidden>
                                {(i.o.by ?? '·').charAt(0).toUpperCase()}
                              </span>
                              <span>
                                <span>{nameOfWho.get(i.o.who ?? '') ?? 'a push'}</span>
                                <span className="iii-cloud-desc iii-cloud-mono">{when(r.at)}</span>
                              </span>
                            </span>
                            <span className="iii-cloud-dep-acts">
                              {going && d ? (
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  aria-label={`Follow deployment #${r.number}`}
                                  onClick={() => go(openDeploy(d))}
                                >
                                  Follow
                                </Button>
                              ) : i.kind === 'needs' ? (
                                // A deployment iii cloud holds waits for the person's approval, on Review plan.
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  aria-label={`Open deployment #${r.number}`}
                                  onClick={() => go(reviewOf(r))}
                                >
                                  Review
                                </Button>
                              ) : bad && d ? (
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  className="iii-cloud-diagbtn"
                                  aria-expanded={peek}
                                  aria-label={`Diagnosis of #${r.number}`}
                                  onClick={() => setOpened(peek ? null : r.id)}
                                >
                                  Diagnosis
                                </Button>
                              ) : rollback && target ? (
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  aria-label={`Roll back to #${r.number}`}
                                  disabled={locked}
                                  onClick={() => onRollback?.(target)}
                                >
                                  Roll back
                                </Button>
                              ) : !d && url ? (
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
                              {d ? (
                                <DropdownMenu>
                                  <DropdownMenuTrigger
                                    className="iii-cloud-more"
                                    aria-label={`More for deployment #${r.number}`}
                                  >
                                    <Ellipsis size={16} aria-hidden />
                                  </DropdownMenuTrigger>
                                  <DropdownMenuContent align="end">
                                    <DropdownMenuItem onSelect={() => go(openDeploy(d))}>
                                      {`Open #${r.number}'s record`}
                                    </DropdownMenuItem>
                                    <DropdownMenuItem onSelect={() => go({ at: 'logs', env: envId, deploy: r.id })}>
                                      {`Open #${r.number}'s lines in Logs`}
                                    </DropdownMenuItem>
                                  </DropdownMenuContent>
                                </DropdownMenu>
                              ) : null}
                            </span>
                          </div>
                          {peek && d ? (
                            <FailurePeek
                              host={host}
                              status={status}
                              deploy={d}
                              servingNumber={servingNumber}
                              go={go}
                              onRetry={setRetrying}
                              after={
                                <>
                                  {rollbackTo('sm')}
                                  {url ? (
                                    <Button asChild variant="secondary" size="sm">
                                      <a href={d.console_url} target="_blank" rel="noreferrer">
                                        <ExternalLink size={16} aria-hidden />
                                        Open in iii cloud
                                        <NewTabHint />
                                      </a>
                                    </Button>
                                  ) : null}
                                </>
                              }
                            />
                          ) : null}
                        </li>
                      )
                    })}
                  </Fragment>
                )
              })}
            </ul>
          </>
        )}
      </cl.Panel>
      {retrying ? (
        <RetryDialog
          host={host}
          status={status}
          deploy={retrying}
          onClose={() => setRetrying(null)}
          onDone={(id) => {
            setRetrying(null)
            retry?.()
            if (id) go({ at: 'deploy', env: envId, deploy: id })
          }}
        />
      ) : null}
    </>
  )
}

const SOURCE_WORD: Record<string, string> = {
  push: 'Push',
  machine: 'This machine',
  merge: 'Merge',
  console: 'iii cloud console',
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
