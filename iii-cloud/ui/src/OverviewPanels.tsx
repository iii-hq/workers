// The Overview's panels in the cloud's look: Health (its strip and the requests chart), Workers as a table, Data, the
// project's other environments, and the activity list with its stamps. Reads are GETs through `iii-cloud::api`.

import type { Host } from '@iii-dev/console-ui'
import { Button, Eyebrow, Skeleton } from '@iii-dev/console-ui'
import { ArrowUpRight, Box, Database, FolderOpen, HardDrive, Layers, ListOrdered, Plus } from 'lucide-react'
import { useState } from 'react'
import { useCloud } from './api'
import { clock } from './asked'
import * as cl from './cloud'
import { useMachineUsage, useTraffic } from './cloudData'
import { blockingCount } from './findings'
import { canOpenIde, openInIde } from './ide'
import { ago, cap, deployOrigin, plainMessage, plural, sha7, sourceLabel, type Tone, tilde } from './model'
import { newEnvironmentWhy } from './NewEnvDialog'
import { monoShas, NewTabHint, Notice, type ReadState, RetryButton } from './parts'
import type { Route } from './route'
import type {
  Activity,
  EnvTraffic,
  Health,
  Machines,
  MachineUsage,
  Resources,
  Status,
  TrafficBucket,
  TrafficPeriod,
  WorkerError,
} from './types'

/** The console's tones on the cloud's: live is the running blue, edge and ghost are not deployed. */
export const cloudTone = (t: Tone | undefined): cl.CloudTone =>
  t === 'ok' || t === 'warn' || t === 'alert' ? t : t === 'live' ? 'info' : 'idle'

/** A column head: the cloud's mono caps, through the Eyebrow. */
const Th = ({ children }: { children: string }) => (
  <th scope="col">
    <Eyebrow>{children}</Eyebrow>
  </th>
)

/** A panel's shape while it reads: its head band and a few rows, never a line of loose text (C10). */
export function PanelSkeleton({ rows = 3, label }: { rows?: number; label: string }) {
  return (
    <cl.Panel title={<Skeleton className="cl-ov-skel-title" />} flush aria-busy="true" aria-label={label} role="region">
      <ol className="cl-ov-rows">
        {Array.from({ length: rows }, (_, n) => (
          <li key={n} className="cl-ov-row">
            <Skeleton className="cl-ov-skel" />
          </li>
        ))}
      </ol>
    </cl.Panel>
  )
}

/** A read that failed, in the page's one pattern (C9): the alert Notice with the page's words and a retry. */
export function ReadFailed({
  what,
  error,
  note,
  retry,
}: {
  what: string
  error?: WorkerError | null
  note?: string
  retry?: () => void
}) {
  return (
    <Notice
      variant="alert"
      headline={`${what.replace(/^(?!iii )./, (c) => c.toUpperCase())} couldn't be read`}
      detail={note ?? (error ? plainMessage(error) : undefined)}
      action={
        retry ? (
          <RetryButton
            label="Try again"
            onRetry={() => {
              retry()
              return new Promise((done) => setTimeout(done, 800))
            }}
          />
        ) : undefined
      }
    />
  )
}

/** What a panel shows while its read is out (a skeleton) or after it failed (the Notice). */
export function Unread({
  what,
  state,
  retry,
  note,
  rows,
}: {
  what: string
  state: Exclude<ReadState, 'ok'>
  retry?: () => void
  note?: string
  rows?: number
}) {
  return state === 'reading' ? (
    <PanelSkeleton rows={rows} label={`Reading ${what}`} />
  ) : (
    <ReadFailed what={what} note={note} retry={retry} />
  )
}

/** A panel-head link out to iii cloud: a ghost sm button with the arrow, "… in iii cloud" (C11). */
export function CloudLink({ href, children }: { href: string; children: string }) {
  return (
    <Button asChild variant="ghost" size="sm">
      <a href={href} target="_blank" rel="noreferrer">
        {children}
        <ArrowUpRight aria-hidden />
        <NewTabHint />
      </a>
    </Button>
  )
}

// ---- Health: numbers from the router's counters and the machines' usage ----

/** 1234 is "1.2K", 3_400_000 "3.4M"; small numbers stay whole. */
export function compact(n: number): string {
  if (n < 1000) return String(n)
  const [v, u] = n < 1_000_000 ? [n / 1000, 'K'] : [n / 1_000_000, 'M']
  return `${v >= 100 ? Math.round(v) : Math.round(v * 10) / 10}${u}`
}

export type Totals = { requests: number; errors: number; timed: number; bounds: [number, number][] }

/** What the buckets add up to; `bounds` is each latency bound in ms with the timed requests under it. */
export function totalsOf(buckets: TrafficBucket[]): Totals {
  const t: Totals = {
    requests: 0,
    errors: 0,
    timed: 0,
    bounds: [
      [100, 0],
      [300, 0],
      [1200, 0],
      [5000, 0],
    ],
  }
  for (const b of buckets) {
    t.requests += b.requests
    t.errors += b.errors
    t.timed += b.timed
    t.bounds[0][1] += b.under_100ms
    t.bounds[1][1] += b.under_300ms
    t.bounds[2][1] += b.under_1200ms
    t.bounds[3][1] += b.under_5s
  }
  return t
}

/** The smallest bound that `share` of the timed requests fit under: "< 300", or "> 5000" when even that is too small. */
export function latencyBound(t: Totals, share: number): { ms: number; over: boolean } | null {
  if (!t.timed) return null
  const hit = t.bounds.find(([, under]) => under / t.timed >= share)
  return hit ? { ms: hit[0], over: false } : { ms: 5000, over: true }
}

/** A bucket is red when its 5xx pass 1 % of its requests (CLOUD-DESIGN §4): never a whole chart for one bucket. */
export const erroring = (b: { requests: number; errors: number }) => b.requests > 0 && b.errors / b.requests > 0.01

/** The share of 5xx in "0.2%" (two decimals under 1 %, one over, never "0%" while any failed). */
export function share(errors: number, requests: number): string {
  if (!requests) return '0%'
  const p = (errors / requests) * 100
  return `${p === 0 ? 0 : p < 1 ? Math.max(0.01, Math.round(p * 100) / 100) : Math.round(p * 10) / 10}%`
}

const READING_MS = 15 * 60_000

/** The busiest replica among the groups' latest readings of the last 15 minutes, or null when none reported. */
export function busiest(usage: MachineUsage | null | undefined, now = Date.now()) {
  let best: { group: string; cpu: number; memory: number | null } | null = null
  for (const g of usage?.groups ?? []) {
    const p = g.points[g.points.length - 1]
    if (!p || now - Date.parse(p.at) > READING_MS) continue
    if (!best || p.replica_cpu_millicores > best.cpu)
      best = { group: g.name, cpu: p.replica_cpu_millicores, memory: p.replica_memory_bytes }
  }
  return best
}

export const memoryOf = (bytes: number): [string, string] =>
  bytes >= 1024 ** 3
    ? [(bytes / 1024 ** 3).toFixed(1), 'GiB']
    : [String(Math.max(1, Math.round(bytes / 1024 ** 2))), 'MiB']

const WINDOW: Record<TrafficPeriod, [string, number]> = {
  '1h': ['hour', 60],
  '24h': ['24 hours', 24 * 60],
  '7d': ['7 days', 7 * 24 * 60],
}

const stamp = (b: TrafficBucket, period: TrafficPeriod) => (period === '7d' ? clock(b.start) : clock(b.start).slice(-5))

/** Requests per bucket as bars, 5xx buckets red only past 1 %; or the same buckets as a table. */
function TrafficChart({
  buckets,
  period,
  view,
}: {
  buckets: TrafficBucket[]
  period: TrafficPeriod
  view: 'chart' | 'table'
}) {
  if (view === 'table') {
    return (
      <div className="cl-ov-scroll">
        <table className="cl-ov-table" aria-label="Requests by time">
          <thead>
            <tr>
              <Th>Time</Th>
              <Th>Requests</Th>
              <Th>5xx</Th>
              <Th>Share</Th>
            </tr>
          </thead>
          <tbody>
            {[...buckets].reverse().map((b) => (
              <tr key={b.start} data-tone={erroring(b) ? 'alert' : undefined}>
                <td className="cl-ov-mono">{stamp(b, period)}</td>
                <td className="cl-ov-mono">{b.requests}</td>
                <td className="cl-ov-mono">{b.errors}</td>
                <td className="cl-ov-mono">{share(b.errors, b.requests)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    )
  }
  const top = Math.max(1, ...buckets.map((b) => b.requests))
  return (
    <div className="cl-ov-chart" role="img" aria-label="Requests at the router">
      <span className="cl-ov-axis">
        <span>{compact(top)}</span>
        <span>0</span>
      </span>
      <span className="cl-ov-bars">
        {buckets.map((b) => (
          <span
            key={b.start}
            className="cl-ov-bar"
            data-tone={erroring(b) ? 'alert' : undefined}
            style={{ height: `${Math.max(2, (b.requests / top) * 100)}%` }}
            title={`${stamp(b, period)} · ${plural(b.requests, 'request')}${b.errors ? `, ${b.errors} 5xx` : ''}`}
          />
        ))}
      </span>
      <span className="cl-ov-xaxis">
        <span>{buckets[0] ? stamp(buckets[0], period) : ''}</span>
        <span>Now</span>
      </span>
    </div>
  )
}

/**
 * The cloud's second strip and its chart: requests, 5xx, latency, and the busiest replica's CPU and memory, for 1 hour,
 * 24 hours or 7 days. A read that fails or finds no traffic says so in the cell, in one line.
 */
export function HealthStrip({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const [period, setPeriod] = useState<TrafficPeriod>('24h')
  const [view, setView] = useState<'chart' | 'table'>('chart')
  const traffic = useTraffic(host, status, envId, period)
  const usage = useMachineUsage(host, status, envId)
  const t: EnvTraffic | null = traffic.data
  const [word, minutes] = WINDOW[period]
  const sum = t ? totalsOf(t.buckets) : null
  const failed = !!traffic.error && !t
  const note = failed ? 'iii cloud did not answer' : traffic.loading && !t ? 'Reading' : null
  const none = !!sum && sum.requests === 0
  const p95 = sum ? latencyBound(sum, 0.95) : null
  const p50 = sum ? latencyBound(sum, 0.5) : null
  const busy = busiest(usage.data)
  const reading = usage.error && !usage.data ? 'iii cloud did not answer' : 'No reading in the last 15 min'
  const [memValue, memUnit] = busy?.memory != null ? memoryOf(busy.memory) : ['—', '']
  return (
    <section className="cl-ov-health" aria-label="Health">
      <div className="cl-ov-sechead">
        <Eyebrow>{`Health · last ${word}`}</Eyebrow>
        <cl.RangeToggle<TrafficPeriod> value={period} onChange={setPeriod} ranges={['1h', '24h', '7d']} />
      </div>
      <cl.KpiStrip label="Health">
        <cl.Kpi
          label="Requests"
          value={sum && !none ? compact(sum.requests) : sum ? '0' : '—'}
          sub={
            note ??
            (none
              ? `No requests in the last ${word}`
              : sum
                ? `${Math.max(1, Math.round(sum.requests / minutes))} a minute on average`
                : '')
          }
        />
        <cl.Kpi
          label="Server errors · 5xx"
          value={sum && !none ? share(sum.errors, sum.requests) : '—'}
          unit={sum && !none ? 'of requests' : undefined}
          tone={sum && !none && sum.requests && sum.errors / sum.requests > 0.01 ? 'alert' : undefined}
          sub={note ?? (none ? 'No requests to count' : sum ? plural(sum.errors, 'request') : '')}
        />
        <cl.Kpi
          label="Latency"
          value={p95 ? `${p95.over ? '>' : '<'} ${p95.ms}` : '—'}
          unit={p95 ? 'ms for 95%' : undefined}
          sub={note ?? (p50 ? `median ${p50.over ? 'over' : 'under'} ${p50.ms} ms` : none ? 'No timed requests' : '')}
        />
        <cl.Kpi
          label="CPU · busiest replica"
          value={busy ? String(busy.cpu) : '—'}
          unit={busy ? `m · ${busy.group}` : undefined}
          sub={busy ? 'millicores, latest reading' : reading}
        />
        <cl.Kpi
          label="Memory · busiest replica"
          value={memValue}
          unit={busy?.memory != null ? `${memUnit} · ${busy.group}` : undefined}
          sub={busy ? 'latest reading' : reading}
        />
      </cl.KpiStrip>
      <cl.Panel
        title="Requests at the router"
        end={sum && !none ? <cl.ViewToggle value={view} onChange={setView} /> : undefined}
        flush={view === 'table' && !!sum && !none}
        aria-label="Requests at the router"
        role="region"
      >
        {t && sum && !none ? (
          <>
            <TrafficChart buckets={t.buckets} period={period} view={view} />
            <p className="cl-ov-foot">
              {t.as_of ? `Counted at the router · last at ${clock(t.as_of)}` : 'Counted at the router'}
              {view === 'chart' ? (
                <>
                  <span className="cl-ov-legend">
                    <i aria-hidden />
                    Requests
                  </span>
                  <span className="cl-ov-legend">
                    <i data-tone="alert" aria-hidden />
                    Past 1 % server errors
                  </span>
                </>
              ) : null}
            </p>
          </>
        ) : (
          <div className="cl-ov-chartstate">
            {failed ? (
              <ReadFailed what="the requests" error={traffic.error} retry={traffic.refetch} />
            ) : none ? (
              <p className="cl-ov-line" role="status">{`No requests reached the router in the last ${word}.`}</p>
            ) : (
              <Skeleton className="cl-ov-skel-chart" aria-busy="true" />
            )}
          </div>
        )}
      </cl.Panel>
    </section>
  )
}

// ---- Workers ----

/** A group's workers shown before "Show more": a group of dozens stays a few lines tall. */
const CHIPS = 12

/** The workers by machine group, as the cloud's table: state, what it runs, its machines; the engine under it. */
export function WorkersTable({
  health,
  read = 'ok',
  error,
  retry,
  machines,
  restartUrl,
}: {
  health: Health | null
  /** The health read's state: a read that failed or goes says so, it never hides the panel as if there were no workers. */
  read?: ReadState
  error?: WorkerError | null
  retry?: () => void
  machines: Machines | null
  /** The environment in iii cloud: a restart or a new size is made there, never from this page. */
  restartUrl?: string | null
}) {
  const [opened, setOpened] = useState<string[]>([])
  if (!health && read !== 'ok')
    return <Unread what="the workers" state={read} retry={retry} note={error ? plainMessage(error) : undefined} />
  if (!health?.workers?.length) return null
  const ws = [...health.workers].sort((a, b) => a.worker.localeCompare(b.worker))
  const up = ws.filter((w) => w.ready).length
  const restarts = (w: (typeof ws)[number]) => w.crashloop || (w.restarts ?? 0) > 0
  const trouble = up < ws.length || ws.some(restarts)
  const groups = [...new Set(ws.map((w) => w.group ?? ''))].sort()
  const engine = machines?.engine
  return (
    <cl.Panel
      title="Workers"
      count={`${up} of ${ws.length} up`}
      end={
        restartUrl ? (
          <CloudLink href={restartUrl}>{trouble ? 'Restart in iii cloud' : 'Adjust size in iii cloud'}</CloudLink>
        ) : undefined
      }
      flush
      aria-label="Workers"
      role="region"
    >
      <div className="cl-ov-scroll">
        <table className="cl-ov-table" data-stack="">
          <thead>
            <tr>
              <Th>Group</Th>
              <Th>State</Th>
              <Th>Runs</Th>
              <Th>Machine</Th>
            </tr>
          </thead>
          <tbody>
            {groups.map((g) => {
              const mine = ws.filter((w) => (w.group ?? '') === g)
              const m = machines?.groups.find((x) => x.name === g)
              const down = mine.filter((w) => !w.ready).length
              const all = opened.includes(g)
              const hidden = Math.max(0, mine.length - CHIPS)
              const shown = [
                ...mine.filter((w) => !w.ready || restarts(w)),
                ...mine.filter((w) => w.ready && !restarts(w)),
              ]
              const state: { label: string; tone: cl.CloudTone } = down
                ? { label: `${down} not ready`, tone: 'alert' }
                : mine.some(restarts)
                  ? { label: 'Restarting', tone: 'warn' }
                  : { label: 'Running', tone: 'ok' }
              return (
                <tr key={g} aria-label={g ? `Group ${g}` : 'No group'}>
                  <th scope="row" className="cl-ov-group">
                    {g || 'No group'}
                  </th>
                  <td>
                    <span className="cl-ov-state">
                      <cl.Dot tone={state.tone} />
                      {state.label}
                    </span>
                  </td>
                  <td>
                    <ul className="cl-ov-chips">
                      {(all ? shown : shown.slice(0, CHIPS)).map((w) => (
                        <li key={w.worker}>
                          <cl.Chip>
                            {!w.ready ? <cl.Dot tone="alert" /> : restarts(w) ? <cl.Dot tone="warn" /> : null}
                            {w.restarts ? `${w.worker} (${w.restarts})` : w.worker}
                          </cl.Chip>
                        </li>
                      ))}
                      {hidden ? (
                        <li>
                          <button
                            type="button"
                            className="iii-cloud-linkbtn"
                            aria-expanded={all}
                            onClick={() => setOpened(all ? opened.filter((x) => x !== g) : [...opened, g])}
                          >
                            {all ? 'Show less' : `Show ${hidden} more`}
                          </button>
                        </li>
                      ) : null}
                    </ul>
                  </td>
                  <td className="cl-ov-mono cl-ov-machine">
                    {m ? `${plural(m.replicas.current, 'machine')} · ${m.effective_size ?? m.size}` : ''}
                  </td>
                </tr>
              )
            })}
          </tbody>
        </table>
      </div>
      {engine ? (
        <p className="cl-ov-foot">{`Engine iii ${engine.version} · ${engine.status === 'ready' ? 'running' : engine.status}`}</p>
      ) : null}
    </cl.Panel>
  )
}

// ---- Data ----

const KIND: Record<string, [string, typeof Box]> = {
  database: ['Postgres', Database],
  state: ['State', Layers],
  queue: ['Queue', ListOrdered],
  storage: ['Storage', HardDrive],
}

/** What iii cloud made for the environment: a database, state; a row each with its icon and whether it is ready. */
export function DataList({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const read = useCloud<Resources>(host, status, envId, '/resources')
  const r = read.data
  const state: ReadState = read.data ? 'ok' : read.error ? 'failed' : 'reading'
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
  return (
    <cl.Panel title="Data" end="made by iii cloud" flush aria-label="Data" role="region">
      <ul className="cl-ov-rows">
        {r.resources.map((x) => {
          const [kind, Icon] = KIND[x.kind] ?? [cap(x.kind), Box]
          return (
            <li key={x.id} className="cl-ov-row">
              <span className="cl-ov-icon" aria-hidden>
                <Icon />
              </span>
              <span className="cl-ov-text">
                <span className="cl-ov-strong">{`${kind} ${x.alias}`}</span>
                <span className="cl-ov-sub">
                  {[x.tier ? cap(x.tier) : null, x.used_by?.length ? `used by ${x.used_by.join(', ')}` : null]
                    .filter(Boolean)
                    .join(' · ')}
                </span>
              </span>
              <span className="cl-ov-state">
                <cl.Dot tone={x.status === 'ready' ? 'ok' : 'warn'} />
                {cap(x.status)}
              </span>
            </li>
          )
        })}
      </ul>
    </cl.Panel>
  )
}

// ---- Folder ----

/** The project's folder on this machine (canvas b03): its path, the branch the copy follows, the agent's copy, Open in IDE. */
export function FolderPanel({ host, status, envId }: { host: Host; status: Status; envId: string }) {
  const project = status.project
  const env = project?.environments.find((e) => e.id === envId)?.name ?? ''
  if (!project) return null
  const ide = canOpenIde(host)
  return (
    <cl.Panel title="Folder" flush aria-label="Folder" role="region">
      <div className="cl-ov-folder">
        <cl.Facts>
          <cl.Fact label="Path">
            {ide ? (
              <button
                type="button"
                className="iii-cloud-linkbtn iii-cloud-mono"
                title={`Open ${project.path} in the IDE`}
                onClick={() => openInIde(host, { type: 'source-control', cwd: project.path })}
              >
                {tilde(project.path)}
              </button>
            ) : (
              <span className="iii-cloud-mono" title={project.path}>
                {tilde(project.path)}
              </span>
            )}
          </cl.Fact>
          {/* The branch the copy follows, named as every place names it (never the copy's own). */}
          {project.workspace?.mode === 'worktree' ? (
            <>
              <cl.Fact label="Branch">{sourceLabel(status, env)}</cl.Fact>
              <cl.Fact label="Your agent">
                {'works in a copy '}
                <span className="iii-cloud-mono" title={project.workspace.path}>
                  {tilde(project.workspace.path)}
                </span>
              </cl.Fact>
            </>
          ) : null}
        </cl.Facts>
      </div>
      {ide ? (
        <div className="cl-ov-foot">
          <Button
            variant="ghost"
            size="sm"
            onClick={() => openInIde(host, { type: 'source-control', cwd: project.path })}
          >
            <FolderOpen aria-hidden />
            Open in IDE
          </Button>
        </div>
      ) : null}
    </cl.Panel>
  )
}

// ---- Other environments ----

/** The project's other environments, each with its branch and state, and New environment. */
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
  // The only environment has no others to list: a new one is the header switch's.
  if (!others.length) return null
  return (
    <cl.Panel
      title="Other environments"
      end={
        <Button
          variant="ghost"
          size="sm"
          disabled={!!why}
          title={why ?? undefined}
          onClick={() => go({ at: 'env', env: envId, newEnv: true })}
        >
          <Plus aria-hidden />
          New environment
        </Button>
      }
      flush
      aria-label="Other environments"
      role="region"
    >
      <ul className="cl-ov-rows">
        {others.map((e) => (
          <li key={e.id} className="cl-ov-row">
            <cl.Dot tone={cloudTone(lines[e.id]?.tone)} ring={!lines[e.id]} />
            <span className="cl-ov-text">
              <span className="cl-ov-strong cl-ov-mono">{e.name}</span>
              <span className="cl-ov-sub">{[e.branch, lines[e.id]?.text].filter(Boolean).join(' · ')}</span>
            </span>
            <Button variant="secondary" size="sm" onClick={() => go({ at: 'env', env: e.id })}>
              Open
            </Button>
          </li>
        ))}
      </ul>
    </cl.Panel>
  )
}

// ---- Activity ----

/** The stamp of an entry by its kind: what happened, and the tone of how it went. */
const STAMPS: [RegExp, string, cl.CloudTone?][] = [
  [/fail|crashloop/, 'Failed', 'alert'],
  [/need_action/, 'Held', 'warn'],
  [/rollback/, 'Rollback'],
  [/replac/, 'Replaced'],
  [/expire/, 'Expired'],
  [/restart/, 'Restart', 'warn'],
  [/^deployment\./, 'Deploy', 'ok'],
  [/secret|variable|config/, 'Config'],
  [/machine|size|scale|engine/, 'Machines'],
  [/domain/, 'Domain'],
  [/environment|settings/, 'Settings'],
]
/** A kind that is none of those is named by its first word ("resource.create" is Resource). */
const stampOf = (type: string): [string, cl.CloudTone?] => {
  const k = STAMPS.find(([re]) => re.test(type))
  return k ? [k[1], k[2]] : [cap(type.split('.')[0] || 'Change')]
}

/** This machine's check of the environment, as an Activity row: what it found, and how it ran. */
function checkRow(c: NonNullable<Status['check']>, n: number) {
  const sha = sha7(c.commit)
  const running = c.run?.status === 'running'
  return {
    id: `check-${c.id}`,
    at: c.checked_at,
    who: 'This machine',
    stamp: ['Check', running ? 'info' : c.ready ? 'ok' : 'alert'] as [string, cl.CloudTone],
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
  }
}

/** Who did it, as the activity API says its kind: a person by name, an API key, else iii cloud itself. */
const actorOf = (a: Activity['entries'][number]['actor'], me: string | undefined) =>
  a.type === 'user' ? (a.id && a.id === me ? 'You' : a.name) : a.type === 'api_key' ? 'An API key' : 'iii cloud'

/**
 * What happened to the environment, newest first: this machine's check, then iii cloud's own log for it, one entry per
 * deployment in the state it is now. `limit` cuts the list (the Overview's); the Activity tab shows every entry.
 * ponytail: iii cloud's entries don't say a push from GitHub apart from any other system action, so both read "iii cloud".
 */
export function ActivityList({
  host,
  status,
  envId,
  go,
  limit,
  foot,
}: {
  host: Host
  status: Status
  envId: string
  go?: (r: Route) => void
  limit?: number
  foot?: string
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
      return {
        id: e.id,
        at: e.at,
        who: actorOf(e.actor, me),
        stamp: stampOf(e.type),
        what: e.summary,
        sub: local ? cap(deployOrigin(status, local).line) : '',
      }
    }),
  ]
    .sort((x, y) => Date.parse(y.at) - Date.parse(x.at))
    .slice(0, limit)
  const asking = a.loading && !a.data
  return (
    <cl.Panel
      title="Activity"
      end={
        rows.length && go ? (
          <Button variant="ghost" size="sm" onClick={() => go({ at: 'deployments', env: envId })}>
            All deployments
          </Button>
        ) : undefined
      }
      flush
      aria-label="Activity"
      role="region"
    >
      {rows.length ? (
        <ol className="cl-ov-rows">
          {rows.map((r) => (
            <li key={r.id} className="cl-ov-row cl-ov-act">
              <span className="cl-ov-stamp">
                <cl.Stamp tone={r.stamp[1]}>{r.stamp[0]}</cl.Stamp>
              </span>
              <span className="cl-ov-text">
                <span className="cl-ov-title">{monoShas(r.what)}</span>
                {r.sub ? <span className="cl-ov-sub">{r.sub}</span> : null}
              </span>
              <span className="cl-ov-when">
                <span className="iii-cloud-mono">{ago(r.at)}</span>
                {` · ${r.who}`}
              </span>
            </li>
          ))}
        </ol>
      ) : asking ? (
        <ol className="cl-ov-rows" aria-busy="true" aria-label="Reading the activity">
          {[0, 1, 2].map((n) => (
            <li key={n} className="cl-ov-row cl-ov-act">
              <Skeleton className="cl-ov-skel-stamp" />
              <span className="cl-ov-text">
                <Skeleton className="cl-ov-skel" />
                <Skeleton className="cl-ov-skel cl-ov-skel-sub" />
              </span>
            </li>
          ))}
        </ol>
      ) : a.error ? (
        <div className="cl-ov-panelnote">
          <ReadFailed what={`${env}'s activity`} error={a.error} retry={a.refetch} />
        </div>
      ) : (
        <p className="cl-ov-line">{`Nothing here yet: ${env} has no checks or deployments. The first check of ${env} shows here, then each deployment.`}</p>
      )}
      {rows.length && a.error ? (
        <div className="cl-ov-panelnote">
          <ReadFailed what="iii cloud's entries" error={a.error} retry={a.refetch} />
        </div>
      ) : null}
      {foot ? <p className="cl-ov-foot">{foot}</p> : null}
    </cl.Panel>
  )
}
