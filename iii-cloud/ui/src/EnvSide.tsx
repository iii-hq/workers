// The environment page's reads beyond its deployments (canvas Env5, Env6): the machines and the logs in the Live now
// strip, then Workers, Data and Address beside the deployments, and Activity when nothing is live. Every read is a GET
// through `iii-cloud::api`; a read that fails or answers nothing hides its part.

import type { Host } from '@iii-dev/console-ui'
import { useEffect, useRef, useState } from 'react'
import { useCloud } from './api'
import { clock } from './asked'
import { envPageUrl, plural, when } from './model'
import { Dot, Mono, NewTabHint, SectionCard } from './parts'
import type { Route } from './route'
import type {
  Activity,
  CloudPlan,
  Domains,
  Health,
  LogHistogram,
  Machines,
  PlanIssue,
  Resources,
  Status,
} from './types'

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

/** Each worker and whether it is up, the group it runs in, and whether any restarts. */
export function WorkersPanel({
  health,
  machines,
  restartUrl,
}: {
  health: Health | null
  machines: Machines | null
  /** The environment in the console: a restart is made there, never from this page. */
  restartUrl?: string | null
}) {
  if (!health?.workers?.length) return null
  const groups = machines?.groups ?? []
  const restarting = health.workers.filter((w) => w.crashloop || (w.restarts ?? 0) > 0)
  const down = health.workers.filter((w) => !w.ready)
  const end =
    groups.length === 1
      ? `group ${groups[0].name} · ${groups[0].effective_size ?? groups[0].size}`
      : groups.length
        ? plural(groups.length, 'group')
        : undefined
  const workers = [...health.workers].sort((a, b) => a.worker.localeCompare(b.worker))
  // Several groups run workers of the same name (database, queue, state): each tile sits under its group's name.
  const names = [...new Set(workers.map((w) => w.group ?? ''))].sort()
  const byGroup = names.length > 1 ? names : ['*']
  return (
    <SectionCard title="Workers" end={end ? <span className="iii-cloud-desc">{end}</span> : undefined}>
      {byGroup.map((g) => (
        <div key={g}>
          {g === '*' ? null : <p className="iii-cloud-lbl iii-cloud-faint">{g ? `Group ${g}` : 'No group'}</p>}
          <ul className="iii-cloud-workers">
            {workers
              .filter((w) => g === '*' || (w.group ?? '') === g)
              .map((w) => (
                <li key={`${w.group ?? ''}/${w.worker}`} className="iii-cloud-worker">
                  <Dot tone={!w.ready ? 'alert' : w.crashloop || (w.restarts ?? 0) > 0 ? 'warn' : 'ok'} />
                  {w.worker}
                </li>
              ))}
          </ul>
        </div>
      ))}
      <p className="iii-cloud-desc iii-cloud-workers-foot">
        <span className="iii-cloud-grow">
          {down.length
            ? `${plural(down.length, 'worker')} ${down.length === 1 ? 'is' : 'are'} not ready: ${down.map((w) => w.worker).join(', ')}.`
            : restarting.length
              ? `Restarting: ${restarting.map((w) => `${w.worker}${w.restarts ? ` (${w.restarts})` : ''}`).join(', ')}.`
              : 'All ready, none restarting.'}
        </span>
        {restartUrl ? (
          <a className="iii-cloud-link" href={restartUrl} target="_blank" rel="noreferrer">
            Restart in iii cloud
            <NewTabHint />
          </a>
        ) : null}
      </p>
    </SectionCard>
  )
}

const KIND: Record<string, string> = { database: 'Postgres', state: 'State' }

/** What iii cloud made for the environment: a database, state. */
export function DataPanel({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const r = useCloud<Resources>(host, status, envId, '/resources').data
  if (!r?.resources.length) return null
  return (
    <SectionCard title="Data" flush end={<span className="iii-cloud-desc">made by iii cloud</span>}>
      <ul className="iii-cloud-siderows">
        {r.resources.map((x) => (
          <li key={x.id} className="iii-cloud-siderow">
            <Dot tone={x.status === 'ready' ? 'ok' : 'warn'} />
            <span className="iii-cloud-text">
              {KIND[x.kind] ?? `${x.kind.charAt(0).toUpperCase()}${x.kind.slice(1)}`} <Mono>{x.alias}</Mono>
            </span>
            <span className="iii-cloud-desc">
              {[
                x.status === 'ready' ? null : x.status,
                x.tier ? `${x.tier} tier` : null,
                x.used_by?.length ? `used by ${x.used_by.join(', ')}` : null,
              ]
                .filter(Boolean)
                .join(' · ')}
            </span>
          </li>
        ))}
      </ul>
    </SectionCard>
  )
}

const DOMAIN: Record<string, [string, 'ok' | 'warn' | 'alert']> = {
  active: ['active', 'ok'],
  pending_dns: ['waiting for DNS', 'warn'],
  verifying: ['verifying', 'warn'],
  failed: ['failed', 'alert'],
}

/** The environment's address, and its own domains (or the way to add one). */
export function AddressPanel({
  host,
  status,
  envId,
  envName,
}: {
  host: Host
  status: Status
  envId: string
  envName: string
}) {
  const d = useCloud<Domains>(host, status, envId, '/domains').data
  const url = status.project?.environment?.id === envId ? status.project.environment.url : null
  if (!url && !d?.domains.length) return null
  const console = envPageUrl(status, '', envName)
  return (
    <SectionCard title="Address">
      <div className="iii-cloud-addr">
        {url ? (
          <a className="iii-cloud-mono iii-cloud-url iii-cloud-link" href={url} target="_blank" rel="noreferrer">
            {url.replace(/^https?:\/\//, '')}
            <NewTabHint />
          </a>
        ) : null}
        {d?.domains.map((x) => {
          const [word, tone] = DOMAIN[x.status] ?? [x.status, 'warn']
          return (
            <span key={x.id} className="iii-cloud-row">
              <Dot tone={tone} />
              <Mono>{x.hostname}</Mono>
              <span className="iii-cloud-desc">{word}</span>
            </span>
          )
        })}
        {d && !d.domains.length ? (
          <span className="iii-cloud-desc">
            No domain of your own.
            {console ? (
              <>
                {' '}
                <a className="iii-cloud-link" href={console} target="_blank" rel="noreferrer">
                  Add one in iii cloud
                  <NewTabHint />
                </a>
              </>
            ) : null}
          </span>
        ) : null}
      </div>
    </SectionCard>
  )
}

/** "Bruno started #19 of a9f74ad", "#19 expired after 24 hours": iii cloud's summary, with who did it. */
export function activityLine(e: Activity['entries'][number], me: string | null | undefined): string {
  const said = e.summary.replace(/\.$/, '').replace(/\b[Dd]eployment #/g, '#')
  if (e.actor.type !== 'user') return said
  const who = e.actor.id && e.actor.id === me ? 'You' : e.actor.name
  return `${who} ${said.charAt(0).toLowerCase()}${said.slice(1)}`
}

const SHOWN = 6

/** What happened to the environment, newest first: who started a deploy, what waited, what expired. */
export function ActivityPanel({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const team = status.project?.team?.id
  const cp = status.project?.cloud_project?.id
  const a = useCloud<Activity>(host, status, null, team && cp ? `/teams/${team}/projects/${cp}/activity` : null).data
  // "#19 started" adds nothing to who started it: the start of a deployment is left out.
  const mine = a?.entries.filter((e) => e.environment_id === envId && e.type !== 'deployment.start') ?? []
  if (!mine.length) return null
  const me = status.connection.user?.id
  return (
    <SectionCard title="Activity" flush>
      <ol className="iii-cloud-siderows">
        {mine.slice(0, SHOWN).map((e) => (
          <li key={e.id} className="iii-cloud-siderow">
            <Dot tone={/expire|fail/.test(e.type) ? 'warn' : 'ghost'} />
            <span className="iii-cloud-text">{activityLine(e, me)}</span>
            <span className="iii-cloud-desc">{`${when(e.at)}${when(e.at).includes(':') ? '' : ` ${clock(e.at)}`}`}</span>
          </li>
        ))}
      </ol>
    </SectionCard>
  )
}
