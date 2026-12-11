// The environment page's reads beyond its deployments (canvas Env5, Env6): the machines and the logs in the Live now
// strip, then Workers, Data and Address beside the deployments, and Activity when nothing is live. Every read is a GET
// through `iii-cloud::api`; a read that fails or answers nothing hides its part.

import type { Host } from '@iii-dev/console-ui'
import { EmptyState, Panel, PanelHeader, Skeleton } from '@iii-dev/console-ui'
import {
  ArrowRight,
  Box,
  ChevronDown,
  CircleCheck,
  CirclePause,
  CircleX,
  Clock,
  Database,
  ExternalLink,
  HardDrive,
  Layers,
  ListOrdered,
  LoaderCircle,
  type LucideIcon,
  Plus,
  Rocket,
  RotateCw,
  SlidersHorizontal,
  Undo2,
} from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { useCloud } from './api'
import { blockingCount } from './findings'
import { ago, cap, deployOrigin, plainMessage, plural, sha7, type Tone } from './model'
import { Dot, Mono, monoShas, NewTabHint, type ReadState, readOf, SectionCard, StatePill, Unread } from './parts'
import type { Route } from './route'
import type { Activity, CloudPlan, Health, Machines, PlanIssue, Resources, Status, WorkerError } from './types'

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

// ---- beside the deployments ----

/** A group's workers shown before "Show more": a group of dozens stays a few lines tall. */
const CHIPS = 12

/** Each worker and whether it is up, the group it runs in, and whether any restarts. */
export function WorkersPanel({
  health,
  read = 'ok',
  error,
  retry,
  machines,
  restartUrl,
  narrow,
}: {
  health: Health | null
  /** The health read's state: a read that failed or goes says so, it never hides the panel as if there were no workers. */
  read?: ReadState
  /** Why the read failed: the Unread line says it. */
  error?: WorkerError | null
  retry?: () => void
  machines: Machines | null
  /** The environment in the console: a restart or a new size is made there, never from this page. */
  restartUrl?: string | null
  /** A phone (canvas Ov3): the card is one tappable row; its groups open under it. */
  narrow?: boolean
}) {
  const [folded, setFolded] = useState(true)
  // The groups whose every worker shows; the others show the first CHIPS, those in trouble first.
  const [opened, setOpened] = useState<string[]>([])
  if (!health && read !== 'ok')
    return <Unread what="the workers" state={read} retry={retry} note={error ? plainMessage(error) : undefined} />
  if (!health?.workers?.length) return null
  const ws = [...health.workers].sort((a, b) => a.worker.localeCompare(b.worker))
  const up = ws.filter((w) => w.ready).length
  const restarts = (w: (typeof ws)[number]) => w.crashloop || (w.restarts ?? 0) > 0
  const trouble = up < ws.length || ws.some(restarts)
  // One card per machine group, as iii cloud's console shows them: its state, its machines and its workers.
  const groups = [...new Set(ws.map((w) => w.group ?? ''))].sort()
  const groupsOf = (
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
  )
  if (narrow) {
    return (
      <Panel className="iii-cloud-panel iii-cloud-workrow" role="region" aria-label="Workers">
        <button
          type="button"
          className="iii-cloud-workrow-head"
          aria-expanded={!folded}
          onClick={() => setFolded(!folded)}
        >
          <span className="iii-cloud-twolines">
            <span className="iii-cloud-strong">Workers</span>
            <span className="iii-cloud-desc">{`${up} of ${ws.length} up`}</span>
          </span>
          {folded ? <ArrowRight aria-hidden /> : <ChevronDown aria-hidden />}
        </button>
        {folded ? null : (
          <>
            {groupsOf}
            {restartUrl ? (
              <a
                className="iii-cloud-linkbtn iii-cloud-headlink iii-cloud-workrow-link"
                href={restartUrl}
                target="_blank"
                rel="noreferrer"
              >
                {trouble ? 'Restart in iii cloud' : 'Adjust size in iii cloud'}
                <ExternalLink aria-hidden />
                <NewTabHint />
              </a>
            ) : null}
          </>
        )}
      </Panel>
    )
  }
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
      {groupsOf}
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
  const read = useCloud<Resources>(host, status, envId, '/resources')
  const r = read.data
  const state = readOf(read)
  if (state !== 'ok')
    return (
      <Unread
        what="the data iii cloud made"
        state={state}
        retry={read.refetch}
        note={read.error ? plainMessage(read.error) : undefined}
      />
    )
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

type Mark = 'ok' | 'warn' | 'alert'
/** An entry's round icon and the mark on it (canvas Ov5): the kind says what happened, the mark how it went. */
const ACT_KIND: [RegExp, LucideIcon, Mark?][] = [
  [/fail|crashloop/, CircleX, 'alert'],
  [/need_action/, CirclePause, 'warn'],
  [/rollback/, Undo2],
  [/expire/, Clock],
  [/restart/, RotateCw, 'warn'],
  [/environment\.create/, Plus],
  [/environment\.update|settings|domain/, SlidersHorizontal],
  [/ready/, Rocket, 'ok'],
]
const actKind = (type: string): [LucideIcon, Mark?] => {
  const k = ACT_KIND.find(([re]) => re.test(type))
  return k ? [k[1], k[2]] : [Rocket]
}

/** This machine's check of the environment, as an Activity row: what it found, and how it ran. */
/** `n`: what locks Deploy (`blockingCount`), the number the Check row and the check's title say. */
function checkRow(c: NonNullable<Status['check']>, n: number) {
  const sha = sha7(c.commit)
  const running = c.run?.status === 'running'
  return {
    id: `check-${c.id}`,
    at: c.checked_at,
    who: 'This machine',
    what: running
      ? `Checking ${sha}`
      : c.ready
        ? `Checked ${sha}: passed, ready to deploy.`
        : n
          ? `Checked ${sha}: ${plural(n, 'problem')} to fix.`
          : `Checked ${sha}: not ready to deploy yet.`,
    sub: [
      c.plan.status === 'clean' ? 'Plan accepted' : null,
      c.run?.status === 'passed' ? 'ran here the way iii cloud will' : null,
    ]
      .filter(Boolean)
      .join(' · '),
    icon: (running ? [LoaderCircle] : c.ready ? [CircleCheck, 'ok'] : [CircleX, 'alert']) as [LucideIcon, Mark?],
  }
}

/** Who did it, as the activity API says its kind: a person by name, an API key, else iii cloud itself. */
const actorOf = (a: Activity['entries'][number]['actor'], me: string | undefined) =>
  a.type === 'user' ? (a.id && a.id === me ? 'You' : a.name) : a.type === 'api_key' ? 'An API key' : 'iii cloud'

/**
 * What happened to the environment, newest first (canvas Ov1, Ov5): this machine's check, then iii cloud's own log
 * for this environment, one entry per deployment, in the state it is now. "All deployments" opens the place.
 * ponytail: iii cloud's entries don't say a push from GitHub apart from any other system action, so both read "iii cloud".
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
  const a = useCloud<Activity>(
    host,
    status,
    null,
    team && cp ? `/teams/${team}/projects/${cp}/activity?environment=${envId}` : null,
  )
  const me = status.connection.user?.id
  const c = status.check?.environment_id === envId ? status.check : null
  const env = status.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'
  // Newest first: the first entry of a deployment is its state now; the rest of its life is left out.
  const seen = new Set<string>()
  const mine = (a.data?.entries ?? []).filter((e) => {
    const n = e.type.startsWith('deployment.') ? e.summary.match(/#(\d+)/)?.[1] : undefined
    if (!n || seen.has(n)) return !n
    seen.add(n)
    return true
  })
  const rows = [
    ...(c ? [checkRow(c, blockingCount(status, envId))] : []),
    ...mine.map((e) => {
      const n = e.type.startsWith('deployment.') ? Number(e.summary.match(/#(\d+)/)?.[1]) : 0
      const local = n ? status.deploys.find((d) => d.environment_id === envId && d.number === n) : undefined
      const who = actorOf(e.actor, me)
      return {
        id: e.id,
        at: e.at,
        who,
        what: e.summary,
        sub: local ? cap(deployOrigin(status, local).line) : '',
        icon: actKind(e.type),
      }
    }),
  ]
    .sort((x, y) => Date.parse(y.at) - Date.parse(x.at))
    .slice(0, SHOWN)
  const asking = a.loading && !a.data
  return (
    <Panel className="iii-cloud-panel" role="region" aria-label="Activity">
      <PanelHeader className="iii-cloud-panel-head">
        <span>Activity</span>
        {rows.length ? (
          <button
            type="button"
            className="iii-cloud-linkbtn iii-cloud-headlink"
            onClick={() => go({ at: 'deployments', env: envId })}
          >
            All deployments
            <ArrowRight aria-hidden />
          </button>
        ) : null}
      </PanelHeader>
      {rows.length ? (
        <ol className="iii-cloud-activity">
          {rows.map((r) => {
            const [Icon, mark] = r.icon
            return (
              <li key={r.id} className="iii-cloud-actrow">
                <span className="iii-cloud-acticon" data-mark={mark} aria-hidden>
                  <Icon />
                </span>
                <span className="iii-cloud-twolines">
                  <span className="iii-cloud-acttext">
                    <span className="iii-cloud-strong">{r.who}</span>
                    {' · '}
                    {monoShas(r.what)}
                  </span>
                  {r.sub ? <span className="iii-cloud-desc">{r.sub}</span> : null}
                </span>
                <span className="iii-cloud-desc iii-cloud-actwhen">{ago(r.at)}</span>
              </li>
            )
          })}
        </ol>
      ) : asking ? (
        <ol className="iii-cloud-activity" aria-busy="true" aria-label="Reading the activity">
          {[0, 1, 2].map((n) => (
            <li key={n} className="iii-cloud-actrow">
              <Skeleton className="iii-cloud-actskel-icon" />
              <span className="iii-cloud-twolines">
                <Skeleton className="iii-cloud-actskel-line" />
                <Skeleton className="iii-cloud-actskel-line" data-short="" />
              </span>
            </li>
          ))}
        </ol>
      ) : a.error ? (
        <EmptyState
          compact
          title={plainMessage(a.error)}
          description={`${env}'s activity can't be listed right now.`}
          action={{ label: 'Try again', onClick: a.refetch }}
        />
      ) : (
        <EmptyState
          compact
          icon={Clock}
          title={`Nothing here yet: ${env} has no checks or deployments`}
          description={`The first check of ${env} shows here, then each deployment.`}
        />
      )}
      {rows.length && a.error ? (
        <p className="iii-cloud-desc iii-cloud-panel-pad" role="status">
          {`${plainMessage(a.error as WorkerError)} Its deployments aren't listed. `}
          <button type="button" className="iii-cloud-linkbtn" onClick={a.refetch}>
            Try again
          </button>
        </p>
      ) : null}
      {foot ? <div className="iii-cloud-depfoot">{foot}</div> : null}
    </Panel>
  )
}
