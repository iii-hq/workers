// The environment page's reads beyond its deployments (canvas Env5, Env6): the machines and the logs in the Live now
// strip, then Workers, Data and Address beside the deployments, and Activity when nothing is live. Every read is a GET
// through `iii-cloud::api`; a read that fails or answers nothing hides its part.

import type { Host } from '@iii-dev/console-ui'
import { Panel, PanelHeader, Skeleton } from '@iii-dev/console-ui'
import {
  ArrowRight,
  Box,
  CircleCheck,
  CircleX,
  Database,
  HardDrive,
  Layers,
  ListOrdered,
  LoaderCircle,
  type LucideIcon,
  Rocket,
  RotateCw,
  SlidersHorizontal,
} from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { useCloud } from './api'
import { ago, plural, sha7, type Tone } from './model'
import { Dot, Mono, NewTabHint, SectionCard, StatePill } from './parts'
import type { Route } from './route'
import type { Activity, CloudPlan, Health, LogHistogram, Machines, PlanIssue, Resources, Status } from './types'

/** The plan of a branch that deploys by pull request: its blocking issues, or null when it can deploy (or isn't read). */
export function usePlanBlock(host: Host, status: Status, envId: string, read: boolean) {
  const plan = useCloud<CloudPlan>(host, status, envId, read ? '/plan' : null)
  const p = plan.data
  // Check again's presses, and how many a read has ended since; when iii cloud last answered: an answer that is the
  // same as before still says it was read again, and a read that failed says that instead.
  const asked = useRef(0)
  const [ended, setEnded] = useState(0)
  const [at, setAt] = useState<string | null>(null)
  useEffect(() => {
    if (plan.loading) return
    setEnded(asked.current)
    if (!plan.error) setAt(new Date().toISOString())
  }, [plan.loading])
  const issues = p && !p.can_deploy ? [...p.plan.issues, ...(p.plan.deploy_issues ?? [])].filter(blocks) : []
  return {
    issues: issues.length ? issues : null,
    source: p?.plan.source ?? null,
    again: {
      refetch: () => {
        asked.current += 1
        plan.refetch()
      },
      checking: asked.current > ended,
      at,
      error: plan.error,
    },
  }
}
export type Again = ReturnType<typeof usePlanBlock>['again']

const blocks = (i: PlanIssue) => i.severity === 'block'

/** Where an issue is ("api/worker-compose-prod.yaml:21") and what is wrong, in iii cloud's words. */
export function issueWords(i: PlanIssue): { where: string | null; what: string } {
  const file = i.location?.file ?? null
  const where = file ? `${file}${i.location?.line ? `:${i.location.line}` : ''}` : null
  const said = (i.context?.message || i.message || i.hint || '').trim()
  if (said) {
    // "container 'http': worker directory api/workers/http does not exist" reads as a sentence.
    const m = said.match(/^container '([^']+)': (.*)$/)
    const s = m ? `Container ${m[1]}: the ${m[2]}` : said
    return {
      where,
      what: `${s.charAt(0).toUpperCase()}${s
        .slice(1)
        .replace(/\.$/, '')
        .replace(/ does not exist$/, " doesn't exist")}.`,
    }
  }
  const words = i.code.toLowerCase().replace(/_/g, ' ')
  return { where, what: `${words.charAt(0).toUpperCase()}${words.slice(1)}.` }
}

/** The plan's blocking issues, one row each: where, what, and that the fix is in the repository. */
export function PlanIssues({ issues }: { issues: PlanIssue[] }) {
  return (
    <ul className="iii-cloud-planissues" aria-label="What blocks a deploy">
      {issues.map((i, n) => {
        const w = issueWords(i)
        return (
          <li key={`${i.code}-${n}`} className="iii-cloud-planissue">
            <Mono>{w.where ?? i.code}</Mono>
            <span className="iii-cloud-text">{w.what}</span>
            <span className="iii-cloud-desc">{i.kind === 'fix_in_repo' ? 'fix in the repo' : ''}</span>
          </li>
        )
      })}
    </ul>
  )
}

// ---- the Live now strip's two new cells ----

/** "1 group · 1x · 1 replica", and the room the plan leaves. */
export function MachinesCell({ machines }: { machines: Machines | null }) {
  if (!machines?.groups.length) return null
  const g = machines.groups
  const sizes = [...new Set(g.map((x) => x.effective_size ?? x.size))]
  const replicas = g.reduce((n, x) => n + x.replicas.current, 0)
  const l = machines.limits
  return (
    <div className="iii-cloud-cell">
      <span className="iii-cloud-cell-label">Machines</span>
      <span className="iii-cloud-cell-value">
        {`${plural(g.length, 'group')} · ${sizes.join(', ')} · ${plural(replicas, 'replica')}`}
      </span>
      {l ? (
        <span className="iii-cloud-desc">{`room for ${plural(l.groups, 'group')}, up to ${l.sizes[l.sizes.length - 1]}`}</span>
      ) : null}
    </div>
  )
}

/** Errors and warnings of the last 7 days: one bar per bucket, the errors at its top, and the way to read them. */
export function LogsCell({
  envId,
  histogram,
  go,
}: {
  envId: string
  histogram: LogHistogram | null
  go: (r: Route) => void
}) {
  if (!histogram?.buckets.length) return null
  const b = histogram.buckets
  const errors = b.reduce((n, x) => n + x.error, 0)
  const warns = b.reduce((n, x) => n + x.warn, 0)
  const top = Math.max(1, ...b.map((x) => x.error + x.warn))
  const days = Math.round((b.length * histogram.step_seconds) / 86_400)
  const hours = Math.round(histogram.step_seconds / 3600)
  return (
    <div className="iii-cloud-cell">
      <span className="iii-cloud-cell-label">{`Logs, last ${plural(days, 'day')}`}</span>
      <span
        className="iii-cloud-spark"
        role="img"
        aria-label={`Warnings and errors per ${plural(hours, 'hour')}, last ${plural(days, 'day')}: ${plural(warns, 'warning')} and ${plural(errors, 'error')}`}
      >
        {b.map((x) => {
          const h = x.error + x.warn
          return (
            <span
              key={x.start}
              className="iii-cloud-spark-bar"
              data-empty={h ? undefined : ''}
              style={h ? { height: `${Math.max(3, Math.round((h / top) * 22))}px` } : undefined}
            >
              {x.error ? (
                <span
                  className="iii-cloud-spark-err"
                  style={{ height: `${Math.max(2, Math.round((x.error / h) * 100))}%` }}
                />
              ) : null}
            </span>
          )
        })}
      </span>
      <span className="iii-cloud-desc">
        {errors || warns ? (
          <>
            {errors ? <span className="iii-cloud-alert-text">{plural(errors, 'error')}</span> : 'no errors'}
            {` · ${plural(warns, 'warning')}`}
            {' · '}
            <button
              type="button"
              className="iii-cloud-linkbtn"
              onClick={() => go({ at: 'logs', env: envId, level: 'warn' })}
            >
              Read them
            </button>
          </>
        ) : (
          'no errors or warnings'
        )}
      </span>
    </div>
  )
}

// ---- beside the deployments ----

/** A group's workers shown before "Show more": a group of dozens stays a few lines tall. */
const CHIPS = 12

/** Each worker and whether it is up, the group it runs in, and whether any restarts. */
export function WorkersPanel({
  health,
  machines,
  restartUrl,
}: {
  health: Health | null
  machines: Machines | null
  /** The environment in the console: a restart or a new size is made there, never from this page. */
  restartUrl?: string | null
}) {
  // The groups whose every worker shows; the others show the first CHIPS, those in trouble first.
  const [opened, setOpened] = useState<string[]>([])
  if (!health?.workers?.length) return null
  const ws = [...health.workers].sort((a, b) => a.worker.localeCompare(b.worker))
  const up = ws.filter((w) => w.ready).length
  const restarts = (w: (typeof ws)[number]) => w.crashloop || (w.restarts ?? 0) > 0
  const trouble = up < ws.length || ws.some(restarts)
  // One card per machine group, as iii cloud's console shows them: its state, its machines and its workers.
  const groups = [...new Set(ws.map((w) => w.group ?? ''))].sort()
  return (
    <Panel className="iii-cloud-panel" role="region" aria-label="Workers">
      <PanelHeader className="iii-cloud-panel-head">
        <span className="iii-cloud-row">
          Workers
          <StatePill state={{ label: `${up} of ${ws.length} up`, tone: up === ws.length ? 'ok' : 'alert' }} />
        </span>
        {restartUrl ? (
          <a className="iii-cloud-linkbtn iii-cloud-headlink" href={restartUrl} target="_blank" rel="noreferrer">
            {trouble ? 'Restart in iii cloud' : 'Adjust size in iii cloud'}
            <NewTabHint />
          </a>
        ) : null}
      </PanelHeader>
      <div className="iii-cloud-wgroups">
        {groups.map((g) => {
          const mine = ws.filter((w) => (w.group ?? '') === g)
          const m = machines?.groups.find((x) => x.name === g)
          const down = mine.filter((w) => !w.ready).length
          const all = opened.includes(g)
          const hidden = Math.max(0, mine.length - CHIPS)
          const shown = [...mine.filter((w) => !w.ready || restarts(w)), ...mine.filter((w) => w.ready && !restarts(w))]
          const state: { label: string; tone: Tone } = down
            ? { label: `${down} not ready`, tone: 'alert' }
            : mine.some(restarts)
              ? { label: 'Restarting', tone: 'warn' }
              : { label: 'Running', tone: 'ok' }
          return (
            <section key={g} className="iii-cloud-wgroup" aria-label={g ? `Group ${g}` : 'No group'}>
              <span className="iii-cloud-wgroup-head">
                <span className="iii-cloud-strong">{g || 'No group'}</span>
                <StatePill state={state} />
              </span>
              {m ? (
                <span className="iii-cloud-desc">{`${plural(m.replicas.current, 'machine')} · ${m.effective_size ?? m.size}`}</span>
              ) : null}
              <ul className="iii-cloud-wchips">
                {(all ? shown : shown.slice(0, CHIPS)).map((w) => (
                  <li key={w.worker} className="iii-cloud-wchip">
                    {!w.ready ? <Dot tone="alert" /> : restarts(w) ? <Dot tone="warn" /> : null}
                    {w.restarts ? `${w.worker} (${w.restarts})` : w.worker}
                  </li>
                ))}
                {hidden ? (
                  <li>
                    <button
                      type="button"
                      className="iii-cloud-linkbtn iii-cloud-wmore"
                      aria-expanded={all}
                      onClick={() => setOpened(all ? opened.filter((x) => x !== g) : [...opened, g])}
                    >
                      {all ? 'Show less' : `Show ${hidden} more`}
                    </button>
                  </li>
                ) : null}
              </ul>
            </section>
          )
        })}
      </div>
    </Panel>
  )
}

const KIND: Record<string, [string, LucideIcon]> = {
  database: ['Postgres', Database],
  state: ['State', Layers],
  queue: ['Queue', ListOrdered],
  storage: ['Storage', HardDrive],
}

/** What iii cloud made for the environment: a database, state; a row each with its icon and whether it is ready. */
export function DataPanel({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const r = useCloud<Resources>(host, status, envId, '/resources').data
  if (!r?.resources.length) return null
  const cap = (s: string) => `${s.charAt(0).toUpperCase()}${s.slice(1)}`
  return (
    <SectionCard title="Data" flush end={<span className="iii-cloud-desc">made by iii cloud</span>}>
      <ul className="iii-cloud-siderows">
        {r.resources.map((x) => {
          const [kind, Icon] = KIND[x.kind] ?? [cap(x.kind), Box]
          return (
            <li key={x.id} className="iii-cloud-datarow">
              <span className="iii-cloud-dataicon" aria-hidden>
                <Icon />
              </span>
              <span className="iii-cloud-twolines">
                <span className="iii-cloud-strong">{`${kind} ${x.alias}`}</span>
                <span className="iii-cloud-desc">
                  {[x.tier ? cap(x.tier) : null, x.used_by?.length ? `used by ${x.used_by.join(', ')}` : null]
                    .filter(Boolean)
                    .join(' · ')}
                </span>
              </span>
              <span className="iii-cloud-row">
                <Dot tone={x.status === 'ready' ? 'ok' : 'warn'} />
                {cap(x.status)}
              </span>
            </li>
          )
        })}
      </ul>
    </SectionCard>
  )
}

const SHOWN = 6

const ACT_ICON: Record<string, LucideIcon> = {
  check: CircleCheck,
  failed: CircleX,
  running: LoaderCircle,
  settings: SlidersHorizontal,
  restart: RotateCw,
  deployment: Rocket,
}
const actIcon = (type: string) =>
  ACT_ICON[
    /fail|expire|crashloop/.test(type)
      ? 'failed'
      : /restart/.test(type)
        ? 'restart'
        : /environment\.update|settings|domain/.test(type)
          ? 'settings'
          : 'deployment'
  ]

/** This machine's check of the environment, as an Activity row: what it found, and how it ran. */
function checkRow(c: NonNullable<Status['check']>) {
  const sha = sha7(c.commit)
  const running = c.run?.status === 'running'
  const n = c.problems.length
  return {
    id: `check-${c.id}`,
    at: c.checked_at,
    who: 'This machine',
    what: running
      ? `Checking ${sha}`
      : c.ready
        ? `Checked ${sha}: passed, ready to deploy.`
        : `Checked ${sha}: ${plural(n, 'problem')} to fix.`,
    sub: [
      c.plan.status === 'clean' ? 'Plan accepted' : null,
      c.run?.status === 'passed' ? 'ran here the way iii cloud will' : null,
    ]
      .filter(Boolean)
      .join(' · '),
    icon: running ? ACT_ICON.running : c.ready ? ACT_ICON.check : ACT_ICON.failed,
  }
}

/**
 * What happened to the environment, newest first (canvas Ov1): this machine's check, then iii cloud's own log (who
 * started a deploy, what went live, waited, failed or expired, a change of settings). "All deployments" opens the place.
 */
export function ActivityPanel({
  host,
  status,
  envId,
  go,
  foot,
}: {
  host: Host
  status: Status
  envId: string
  go: (r: Route) => void
  foot?: ReactNode
}) {
  const team = status.project?.team?.id
  const cp = status.project?.cloud_project?.id
  const a = useCloud<Activity>(host, status, null, team && cp ? `/teams/${team}/projects/${cp}/activity` : null)
  // "#19 started" adds nothing to who started it: the start of a deployment is left out.
  const mine = a.data?.entries.filter((e) => e.environment_id === envId && e.type !== 'deployment.start') ?? []
  const me = status.connection.user?.id
  const c = status.check?.environment_id === envId ? status.check : null
  const env = status.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'
  const rows = [
    ...(c ? [checkRow(c)] : []),
    ...mine.map((e) => {
      const said = e.summary.replace(/\.$/, '').replace(/\b[Dd]eployment #/g, '#')
      const who = e.actor.type !== 'user' ? 'iii cloud' : e.actor.id && e.actor.id === me ? 'You' : e.actor.name
      return {
        id: e.id,
        at: e.at,
        who,
        what: `${said.charAt(0).toUpperCase()}${said.slice(1)}.`,
        sub: '',
        icon: actIcon(e.type),
      }
    }),
  ]
    .sort((x, y) => Date.parse(y.at) - Date.parse(x.at))
    .slice(0, SHOWN)
  return (
    <Panel className="iii-cloud-panel" role="region" aria-label="Activity">
      <PanelHeader className="iii-cloud-panel-head">
        <span>Activity</span>
        <button
          type="button"
          className="iii-cloud-linkbtn iii-cloud-headlink"
          onClick={() => go({ at: 'deployments', env: envId })}
        >
          All deployments
          <ArrowRight aria-hidden />
        </button>
      </PanelHeader>
      {rows.length ? (
        <ol className="iii-cloud-activity">
          {rows.map((r) => (
            <li key={r.id} className="iii-cloud-actrow">
              <span className="iii-cloud-acticon" aria-hidden>
                <r.icon />
              </span>
              <span className="iii-cloud-twolines">
                <span className="iii-cloud-acttext">
                  <span className="iii-cloud-strong">{r.who}</span>
                  {` · ${r.what}`}
                </span>
                {r.sub ? <span className="iii-cloud-desc">{r.sub}</span> : null}
              </span>
              <span className="iii-cloud-desc iii-cloud-actwhen">{ago(r.at)}</span>
            </li>
          ))}
        </ol>
      ) : a.loading ? (
        <Skeleton className="iii-cloud-skeleton-row" />
      ) : (
        <p className="iii-cloud-desc iii-cloud-panel-pad">{`Nothing here yet: ${env} has no checks or deployments.`}</p>
      )}
      {foot ? <div className="iii-cloud-depfoot">{foot}</div> : null}
    </Panel>
  )
}
