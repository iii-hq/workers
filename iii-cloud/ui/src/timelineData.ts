// The Overview's Timeline view, apart from drawing it: every track of the environment on one axis (deployments with
// their outcome, the checks run on this machine, config and values, scale events, engine and health events, restarts)
// and, for each change, what it did to the 5xx share of the router's traffic in the hour before it against the hour
// after. Pure: the page reads, this orders and compares. `GET /events` is a stream the worker cannot read, so the
// tracks are built from the lists the page can read.

import type { CloudTone } from './cloud'
import { erroring, share, totalsOf } from './OverviewPanels'
import type {
  Activity,
  CheckSummary,
  CloudDeployment,
  ConfigVersion,
  EnvHealth,
  EnvTraffic,
  ScaleEvent,
  TrafficPeriod,
} from './types'

export const HOUR = 3_600_000
export const PERIOD_MS: Record<TrafficPeriod, number> = { '1h': HOUR, '24h': 24 * HOUR, '7d': 168 * HOUR }

export type TrackId = 'deployments' | 'checks' | 'config' | 'scale' | 'health' | 'restarts'
/** The tracks, top to bottom, with what each is called. */
export const TRACKS: { id: TrackId; label: string }[] = [
  { id: 'deployments', label: 'Deployments' },
  { id: 'checks', label: 'Checks here' },
  { id: 'config', label: 'Config and values' },
  { id: 'scale', label: 'Scaling' },
  { id: 'health', label: 'Engine and health' },
  { id: 'restarts', label: 'Restarts' },
]

/** One thing on the axis. `stamp` is its word (DEPLOY, FAILED, INCIDENT…); `measured`: what it changed can be compared. */
export type Mark = {
  id: string
  track: TrackId
  at: number
  stamp: string
  tone: CloudTone
  /** What it was, in a few words. */
  what: string
  by?: string
  /** A deployment's id, to open its record. */
  deployment?: string
  measured: boolean
}

export type Reads = {
  deployments?: readonly CloudDeployment[]
  checks?: readonly CheckSummary[]
  activity?: Activity['entries']
  versions?: readonly ConfigVersion[]
  scale?: readonly ScaleEvent[]
  health?: EnvHealth | null
}

const first = (s: string) => s.split('\n')[0].trim()
const subject = (m?: string) => (m ? first(m) : undefined)
const sha7 = (s?: string) => s?.slice(0, 7) ?? ''

/** `#38 · feat: publish verifies the tarball · 5a1d017`; a rollback names where it went back to. */
function deploymentWords(d: CloudDeployment, list: readonly CloudDeployment[]) {
  if (d.type === 'rollback') {
    const to = list.find((x) => x.id === d.rollback_of)
    return `#${d.number} · rollback${to ? ` to #${to.number}` : ''}`
  }
  return [`#${d.number}`, subject(d.commit?.message), sha7(d.commit?.sha)].filter(Boolean).join(' · ')
}

/** The marks of every read inside [from, now], oldest first. A read that is missing adds none. */
export function marksOf(r: Reads, from: number, now: number): Mark[] {
  const out: Mark[] = []
  const inside = (at: number) => Number.isFinite(at) && at >= from && at <= now
  const list = r.deployments ?? []
  for (const d of list) {
    const words = deploymentWords(d, list)
    if (d.status === 'needs_action') {
      const at = Date.parse(d.created_at)
      if (inside(at))
        out.push({
          id: `deployment-${d.id}`,
          track: 'deployments',
          at,
          stamp: 'Waiting',
          tone: 'warn',
          what: words,
          deployment: d.id,
          measured: false,
        })
      continue
    }
    if (!d.finished_at) continue
    const at = Date.parse(d.finished_at)
    if (!inside(at)) continue
    if (d.status === 'ready' || d.status === 'replaced')
      out.push({
        id: `deployment-${d.id}`,
        track: 'deployments',
        at,
        stamp: d.type === 'rollback' ? 'Rollback' : 'Deploy',
        tone: d.type === 'rollback' ? 'info' : 'ok',
        what: words,
        deployment: d.id,
        measured: true,
      })
    else if (d.status === 'failed')
      out.push({
        id: `deployment-${d.id}`,
        track: 'deployments',
        at,
        stamp: 'Failed',
        tone: 'alert',
        what: words,
        deployment: d.id,
        measured: true,
      })
  }
  for (const c of r.checks ?? []) {
    const at = Date.parse(c.checked_at)
    if (!inside(at)) continue
    out.push({
      id: `check-${c.id}`,
      track: 'checks',
      at,
      stamp: 'Check',
      tone: c.ready ? 'ok' : 'alert',
      what: c.ready ? `Checked ${sha7(c.commit)}: ready to deploy` : `Checked ${sha7(c.commit)}: ${c.problems} to fix`,
      by: 'This machine',
      measured: false,
    })
  }
  for (const v of r.versions ?? []) {
    const at = Date.parse(v.applied_at)
    if (!inside(at)) continue
    out.push({
      id: `config-${v.number}`,
      track: 'config',
      at,
      stamp: v.status === 'failed' ? 'Config failed' : 'Config',
      tone: v.status === 'failed' ? 'alert' : 'idle',
      what: `v${v.number} applied${v.restarts.length ? `, restarted ${v.restarts.join(', ')}` : ''}`,
      by: v.applied_by ?? undefined,
      measured: v.status !== 'failed',
    })
  }
  for (const e of r.activity ?? []) {
    const [thing, done] = e.type.split('.')
    if ((thing !== 'secret' && thing !== 'variable') || (done !== 'set' && done !== 'delete')) continue
    const at = Date.parse(e.at)
    if (!inside(at)) continue
    out.push({
      id: `activity-${e.id}`,
      track: 'config',
      at,
      stamp: thing === 'secret' ? 'Secret' : 'Variable',
      tone: 'idle',
      what: e.summary.replace(/\.$/, ''),
      by: e.actor.name,
      measured: true,
    })
  }
  for (const s of r.scale ?? []) {
    const at = Date.parse(s.at)
    if (!inside(at)) continue
    out.push({
      id: `scale-${s.group}-${s.at}`,
      track: 'scale',
      at,
      stamp: s.to > s.from ? 'Scale up' : 'Scale down',
      tone: 'idle',
      what: `${s.group}: ${s.from} → ${s.to} replicas${s.reason ? ` (${s.reason})` : ''}`,
      by: 'iii cloud',
      measured: false,
    })
  }
  // `scale` events of health repeat the scale list's; the engine's, restarts and crash loops are health's own.
  for (const e of r.health?.events ?? []) {
    const at = Date.parse(e.at)
    if (!inside(at) || e.type === 'scale') continue
    const incident = e.type === 'crashloop'
    out.push({
      id: `health-${e.type}-${e.at}-${e.worker ?? e.group ?? ''}`,
      track: e.type === 'restart' ? 'restarts' : 'health',
      at,
      stamp: e.type === 'crashloop' ? 'Incident' : e.type === 'engine_restart' ? 'Engine restart' : 'Restart',
      tone: incident ? 'alert' : 'warn',
      what: e.detail || [e.worker ?? e.group, e.type.replace('_', ' ')].filter(Boolean).join(' '),
      by: 'iii cloud',
      measured: false,
    })
  }
  return out.sort((a, b) => a.at - b.at || a.id.localeCompare(b.id))
}

/** The marks of one track, in time order. */
export const trackOf = (marks: readonly Mark[], id: TrackId) => marks.filter((m) => m.track === id)

/** Where a time falls on the axis, 0 to 100. */
export const place = (at: number, from: number, to: number) =>
  Math.min(100, Math.max(0, ((at - from) / (to - from)) * 100))

/** The marks as a list, newest first: what changed (not the checks, which are tracks of their own) and what happened. */
export const changesOf = (marks: readonly Mark[]) => [...marks].sort((a, b) => b.at - a.at || a.id.localeCompare(b.id))

export type Compared = { text: string; tone: 'n' | 'ok' | 'err'; title?: string }

const none = (title: string): Compared => ({ text: '—', tone: 'n', title })

/**
 * The share of 5xx in the hour before a change against the hour after it, from the router's buckets: the whole buckets
 * that end by `at` and those that start at it or later (the one it falls in belongs to neither). Red when the share
 * went past 1 % and up; teal when it came back under; nothing said when either side was not counted.
 */
export function errorsCompared(t: EnvTraffic | null | undefined, at: number, window = HOUR): Compared {
  if (!t?.as_of) return none('The router counted nothing')
  const step = t.step_seconds * 1000
  const since = Date.parse(t.since)
  const asOf = Date.parse(t.as_of)
  const k = Math.max(1, Math.round(window / step))
  if (at < since) return none('The router kept no hour before it')
  const index = Math.floor((at - since) / step)
  const start = (at - since) % step === 0 ? index : index + 1
  const before = t.buckets.filter((b) => {
    const i = Math.round((Date.parse(b.start) - since) / step)
    return i >= index - k && i < index
  })
  const after = t.buckets.filter((b) => {
    const i = Math.round((Date.parse(b.start) - since) / step)
    return i >= start && i < start + k && Date.parse(b.start) < asOf
  })
  if (index - k < 0 || before.length < k) return none('The router did not count the hour before it')
  if (!after.length) return none('Nothing counted after it yet')
  const b = totalsOf(before)
  const a = totalsOf(after)
  if (!b.requests || !a.requests) return none('No request on one side')
  const words = { b: share(b.errors, b.requests), a: share(a.errors, a.requests) }
  if (words.a === words.b) return { text: '=', tone: 'n', title: `${words.a} 5xx before and after` }
  const up = a.errors / a.requests > b.errors / b.requests
  return {
    text: `${words.b} → ${words.a}`,
    tone: up && erroring(a) ? 'err' : !up && erroring(b) && !erroring(a) ? 'ok' : 'n',
    title: '5xx share, the hour before → the hour after',
  }
}
