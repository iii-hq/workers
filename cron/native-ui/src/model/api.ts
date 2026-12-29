/**
 * What the cron worker answers, checked entry by entry: an entry that is not
 * what it should be is left out and the others stay, so a newer or an older
 * worker never empties a screen.
 */

import type { JsonObject } from '@iii-dev/native-ui'
import { type Clock, UTC } from './time'

export type Json = Record<string, unknown>

export const obj = (v: unknown): Json | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Json) : null)
export const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
const str = (v: unknown): string | null => (typeof v === 'string' && v ? v : null)
const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
const among = <T extends string>(v: unknown, of: readonly T[]): T | null => (of.includes(v as T) ? (v as T) : null)
const each = <T>(v: unknown, read: (entry: Json) => T | null): T[] =>
  list(v).flatMap((entry) => {
    const o = obj(entry)
    const one = o && read(o)
    return one ? [one] : []
  })

// ── Schedules ───────────────────────────────────────────────────────────────

export type Origin = 'saved' | 'code' | 'chat'
export type Missed = 'skip' | 'run_once'
export type Overlap = 'skip' | 'queue'

/** When it fires, as the worker says it: on the person's clock when that loses nothing. `custom` shows the expression. */
export type Cadence =
  | { kind: 'every'; everyMs: number; phaseMs: number }
  | { kind: 'days'; days: readonly number[]; times: readonly string[]; timezone: string }
  | { kind: 'once'; at: number }
  | { kind: 'custom' }

export interface FunctionTarget {
  kind: 'function'
  fn: string
  namespace: string | null
  input?: unknown
}
export interface AgentTarget {
  kind: 'agent'
  prompt: string | null
  /** The chat somebody chose for it; null: one of its own. */
  sessionId: string | null
  /** The chat it sends to: the one chosen, or the one it made. Never sent back. */
  chat: string | null
  profile: string | null
  /** What runs its chat; null for iii's own agent. */
  harness: string | null
  /** Where each run goes when it is not the same chat: `new_chat`. */
  eachRun: string | null
  /** A run that finds nothing is left alone. */
  quiet: boolean
  /** Kept as saved when editing the prompt. */
  onlyIf?: JsonObject
  model: string | null
}
export type Target = FunctionTarget | AgentTarget

export type RunStatus = 'running' | 'ok' | 'failed' | 'blocked' | 'interrupted' | 'skipped' | 'missed' | 'sent'
const STATUSES: readonly RunStatus[] = [
  'running',
  'ok',
  'failed',
  'blocked',
  'interrupted',
  'skipped',
  'missed',
  'sent',
]

/** Who asked for a run to be skipped: `agent` when it was one, or a program. */
export interface Asker {
  name: string
  agent: boolean
}

export interface Run {
  /** Also the id of its trace. */
  id: string
  status: RunStatus
  scheduledAt: number | null
  startedAt: number | null
  tookMs: number | null
  error: string | null
  /** Known from its event, which never says why a run went wrong: `error` is still to be read. */
  brief: boolean
  /** Its agent found nothing to report. */
  quiet: boolean
  nothingToDo?: boolean
  check?: string | null
  late: boolean
  /** How many fires it stands for. */
  count: number
  until: number | null
  /** Skipped because somebody asked, not because the run before it was still going. Its event leaves out who. */
  onRequest: boolean
  skippedBy: Asker | null
}

/** The next fire of a schedule, when somebody asked for it not to run. */
export interface Skip {
  at: number
  by: Asker | null
}

/** What only a schedule this worker keeps has. */
export interface Saved {
  revision: number
  missed: Missed
  overlap: Overlap
  timeoutMs: number
  maxFires: number | null
  /** What `maxFires` counts: the fires that came, not the runs by hand. */
  fired: number
  expiresAt: number | null
  /** An agent chose what it calls: the harness checks each run. */
  checked: boolean
  createdBy: string | null
  last: Run | null
  /** The latest run that went wrong, kept until another one does. */
  lastFailed: Run | null
  /** The ids of the runs in progress: with `overlap: 'queue'` one may start before the end of another is written. */
  running: readonly string[]
  /** Before `nextAt`, which is the next one that runs. */
  skip: Skip | null
}

export interface Schedule {
  id: string
  origin: Origin
  name: string | null
  owner: { kind: 'worker' | 'chat' | 'person' | 'agent'; name: string | null; sessionId: string | null }
  target: Target | null
  expression: string
  timezone: string
  cadence: Cadence
  /** On a day it fires on. */
  perDay: number
  enabled: boolean
  nextAt: number | null
  since: number
  endsAt: number | null
  fires: number
  failed: number
  filtered: boolean
  /** Why a saved one cannot run. Nothing else of it counts: it can only be deleted. */
  broken: string | null
  saved: Saved | null
}

export interface Listing {
  /** Whether schedules can be saved: the state worker answers, is still starting, or is not there. */
  store: 'ready' | 'starting' | 'none'
  /** false: what is saved is gone when the state worker stops. */
  durable: boolean | null
  clock: Clock
  schedules: readonly Schedule[]
}

const DAY_NAMES = ['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun']

export function readClock(v: unknown): Clock {
  const o = obj(v)
  const timezone = str(o?.timezone)
  const offsets = each(o?.offsets, (e) => {
    const from = num(e.from)
    const seconds = num(e.seconds)
    return from === null || seconds === null ? null : { from, seconds }
  })
  if (!timezone || !offsets.length) return UTC
  return { timezone, now: num(o?.now) ?? 0, offsets }
}

export function readCadence(v: unknown): Cadence {
  const o = obj(v)
  const custom: Cadence = { kind: 'custom' }
  if (!o) return custom
  if (o.kind === 'every') {
    const everyMs = num(o.every_ms)
    return everyMs && everyMs > 0 ? { kind: 'every', everyMs, phaseMs: num(o.phase_ms) ?? 0 } : custom
  }
  if (o.kind === 'once') {
    const at = num(o.at)
    return at === null ? custom : { kind: 'once', at }
  }
  const all = [0, 1, 2, 3, 4, 5, 6]
  const days =
    o.kind === 'daily'
      ? all
      : o.kind === 'weekdays'
        ? all.slice(0, 5)
        : o.kind === 'weekly'
          ? all.filter((d) => list(o.days).some((name) => String(name).slice(0, 3).toLowerCase() === DAY_NAMES[d]))
          : []
  const times = list(o.times).filter((t): t is string => typeof t === 'string')
  return days.length && times.length ? { kind: 'days', days, times, timezone: str(o.timezone) ?? 'UTC' } : custom
}

export function readTarget(v: unknown): Target | null {
  const o = obj(v)
  if (!o) return null
  const agent = obj(o.agent)
  if (agent) {
    return {
      kind: 'agent',
      prompt: str(agent.prompt),
      sessionId: str(agent.session_id),
      chat: str(agent.chat) ?? str(agent.session_id),
      profile: str(agent.profile),
      harness: str(agent.harness),
      eachRun: str(agent.each_run),
      quiet: agent.quiet === true,
      onlyIf: (obj(agent.only_if) as JsonObject | null) ?? undefined,
      model: str(agent.model),
    }
  }
  const fn = str(o.function_id)
  if (!fn) return null
  const target: FunctionTarget = { kind: 'function', fn, namespace: str(o.namespace) }
  if ('input' in o) target.input = o.input
  return target
}

function readAsker(v: unknown): Asker | null {
  const o = obj(v)
  return o && { name: str(o.name) ?? '', agent: str(o.session_id) !== null }
}

export function readRun(v: unknown): Run | null {
  const o = obj(v)
  const id = str(o?.id)
  const status = among(o?.status, STATUSES)
  if (!o || !id || !status) return null
  return {
    id,
    status,
    scheduledAt: num(o.scheduled_at),
    startedAt: num(o.started_at),
    tookMs: num(o.took_ms),
    error: str(o.error),
    brief: false,
    quiet: o.quiet === true,
    nothingToDo: o.nothing_to_do === true,
    check: str(o.check),
    late: o.late === true,
    count: num(o.count) ?? 1,
    until: num(o.until),
    onRequest: o.on_request === true || obj(o.skipped_by) !== null,
    skippedBy: readAsker(o.skipped_by),
  }
}

export function readSchedule(v: unknown): Schedule | null {
  const o = obj(v)
  const id = str(o?.id)
  const broken = str(o?.broken)
  const expression = str(o?.expression) ?? (broken ? '' : null)
  const origin = among(o?.origin, ['saved', 'code', 'chat'] as const)
  if (!o || !id || expression === null || !origin) return null
  const owner = obj(o.owner)
  const revision = num(o.revision)
  const skippedAt = num(o.skipped_at)
  return {
    id,
    origin,
    name: str(o.name),
    owner: {
      kind: among(owner?.kind, ['worker', 'chat', 'person', 'agent'] as const) ?? 'worker',
      name: str(owner?.name),
      sessionId: str(owner?.session_id),
    },
    target: readTarget(o.target),
    expression,
    timezone: str(o.timezone) ?? 'UTC',
    cadence: readCadence(o.description),
    perDay: num(o.per_day) ?? 0,
    enabled: o.enabled !== false,
    nextAt: num(o.next_at),
    since: num(o.since) ?? 0,
    endsAt: num(o.ends_at),
    fires: num(o.fires) ?? 0,
    failed: num(o.failed) ?? 0,
    filtered: o.filtered === true,
    broken,
    saved:
      origin !== 'saved' || revision === null
        ? null
        : {
            revision,
            missed: among(o.missed, ['skip', 'run_once'] as const) ?? 'skip',
            overlap: among(o.overlap, ['skip', 'queue'] as const) ?? 'skip',
            timeoutMs: num(o.timeout_ms) ?? 0,
            maxFires: num(o.max_fires),
            fired: num(o.fired) ?? 0,
            expiresAt: num(o.expires_at),
            checked: obj(o.authority) !== null,
            createdBy: str(o.created_by),
            last: readRun(o.last),
            lastFailed: readRun(o.last_failed),
            running: list(o.running_ids).filter((id): id is string => typeof id === 'string'),
            skip: skippedAt === null ? null : { at: skippedAt, by: readAsker(o.skipped_by) },
          },
  }
}

export function readListing(v: unknown): Listing {
  const o = obj(v)
  return {
    store: among(o?.store, ['ready', 'starting', 'none'] as const) ?? 'none',
    durable: typeof o?.durable === 'boolean' ? o.durable : null,
    clock: readClock(o?.clock),
    schedules: each(o?.schedules, readSchedule),
  }
}

// ── Fires ───────────────────────────────────────────────────────────────────

/** A run that did not simply go well, on a time axis. */
export interface Mark {
  id: string
  at: number
  status: RunStatus
  count: number
  until: number | null
  onRequest: boolean
  skippedBy: Asker | null
}

/** A schedule's fires in a window: each of them, or a band when there are too many. */
export interface Fires {
  id: string
  at: readonly number[]
  band: { everyMs: number; count: number; spans: readonly { from: number; to: number }[] } | null
  marks: readonly Mark[]
}

export interface Window {
  from: number
  to: number
  clock: Clock
  fires: ReadonlyMap<string, Fires>
}

export const markOfRun = ({ id, status, count, until, onRequest, skippedBy }: Run, at: number): Mark => ({
  id,
  at,
  status,
  count,
  until,
  onRequest,
  skippedBy,
})

export function readFires(v: unknown, from: number, to: number): Window {
  const o = obj(v)
  const rows = each(o?.schedules, (e): Fires | null => {
    const id = str(e.id)
    if (!id) return null
    const band = obj(e.band)
    const everyMs = num(band?.every_ms)
    return {
      id,
      at: list(e.fires).filter((t): t is number => typeof t === 'number' && Number.isFinite(t)),
      band:
        band && everyMs
          ? {
              everyMs,
              count: num(band.count) ?? 0,
              spans: each(band.spans, (s) => {
                const a = num(s.from)
                const b = num(s.to)
                return a === null || b === null ? null : { from: a, to: b }
              }),
            }
          : null,
      marks: each(e.runs, (m) => {
        const run = readRun(m)
        const at = num(m.at)
        return run && at !== null ? markOfRun(run, at) : null
      }),
    }
  })
  return { from, to, clock: readClock(o?.clock), fires: new Map(rows.map((r) => [r.id, r])) }
}

// ── Runs ────────────────────────────────────────────────────────────────────

export interface Runs {
  /** Newest first. */
  runs: readonly Run[]
  /** Of one that fires more than once a minute, newest first. */
  hours: readonly { from: number; ok: number; failed: number; skipped: number; tookMs: number }[]
  totals: Record<'ok' | 'failed' | 'blocked' | 'interrupted' | 'skipped' | 'missed', number> | null
  /** Asks for the ones before. */
  before: string | number | null
}

export function readRuns(v: unknown): Runs {
  const o = obj(v)
  const t = obj(o?.totals)
  const total = (key: string) => num(t?.[key]) ?? 0
  const before = o?.before
  return {
    runs: list(o?.runs).flatMap((r) => readRun(r) ?? []),
    hours: each(o?.hours, (h) => {
      const from = num(h.from)
      if (from === null) return null
      return {
        from,
        ok: num(h.ok) ?? 0,
        failed: num(h.failed) ?? 0,
        skipped: num(h.skipped) ?? 0,
        tookMs: num(h.took_ms) ?? 0,
      }
    }),
    totals: t && {
      ok: total('ok'),
      failed: total('failed'),
      blocked: total('blocked'),
      interrupted: total('interrupted'),
      skipped: total('skipped'),
      missed: total('missed'),
    },
    before: typeof before === 'string' || typeof before === 'number' ? before : null,
  }
}

// ── A preview ───────────────────────────────────────────────────────────────

export interface Preview {
  clock: Clock
  fires: readonly number[]
  cadence: Cadence
  perDay: number
  clashes: readonly { id: string; name: string | null; at: number }[]
}

export function readPreview(v: unknown): Preview {
  const o = obj(v)
  return {
    clock: readClock(o?.clock),
    fires: list(o?.fires).filter((t): t is number => typeof t === 'number'),
    cadence: readCadence(o?.description),
    perDay: num(o?.per_day) ?? 0,
    clashes: each(o?.clashes, (c) => {
      const id = str(c.id)
      const at = num(c.at)
      return id && at !== null ? { id, name: str(c.name), at } : null
    }),
  }
}

// ── What an agent can run as ────────────────────────────────────────────────

/** A profile or a model: what a schedule that starts an agent in a chat of its own runs as. */
export type AsWhat = { profile: string } | { model: string }

export interface Agents {
  profiles: readonly { id: string; name: string; description: string | null; model: string }[]
  models: readonly { id: string; name: string; provider: string | null }[]
  /** Whether there is a harness to start an agent with. */
  harness: boolean
  /** What the latest one saved runs as, when it is still offered. */
  last: AsWhat | null
}

export function readAsWhat(v: unknown): AsWhat | null {
  const o = obj(v)
  const profile = str(o?.profile)
  const model = str(o?.model)
  return profile ? { profile } : model ? { model } : null
}

export function readAgents(v: unknown): Agents {
  const o = obj(v)
  return {
    profiles: each(o?.profiles, (p) => {
      const id = str(p.id)
      const model = str(p.model)
      return id && model ? { id, name: str(p.name) ?? id, description: str(p.description), model } : null
    }),
    models: each(o?.models, (m) => {
      const id = str(m.id)
      return id ? { id, name: str(m.name) ?? id, provider: str(m.provider) } : null
    }),
    harness: o?.harness === true,
    last: readAsWhat(o?.last),
  }
}

// ── Events ──────────────────────────────────────────────────────────────────

export interface RunEvent {
  scheduleId: string
  run: Run
}

export function readRunEvent(v: unknown): RunEvent | null {
  const o = obj(v)
  const scheduleId = str(o?.schedule_id)
  const run = readRun(o?.run)
  return scheduleId && run ? { scheduleId, run: { ...run, brief: true } } : null
}
