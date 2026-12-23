/**
 * What the iii-cloud worker and iii cloud answer, checked entry by entry: an
 * entry that is not what it should be is left out and the others stay, so a
 * newer or an older one never empties a screen. Times come out in epoch ms.
 */

export type Json = Record<string, unknown>

export const obj = (v: unknown): Json | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Json) : null)
export const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
export const str = (v: unknown): string | null => (typeof v === 'string' && v ? v : null)
export const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
const count = (v: unknown): number => Math.max(0, num(v) ?? 0)
const among = <T extends string>(v: unknown, of: readonly T[]): T | null => (of.includes(v as T) ? (v as T) : null)
const each = <T>(v: unknown, read: (entry: Json) => T | null): T[] =>
  list(v).flatMap((entry) => {
    const o = obj(entry)
    const one = o && read(o)
    return one ? [one] : []
  })
/** An RFC 3339 instant as epoch ms; null when it is none. */
export const time = (v: unknown): number | null => {
  if (typeof v !== 'string' || !/^\d{4}-\d\d-\d\dT/.test(v)) return null
  const at = Date.parse(v)
  return Number.isNaN(at) ? null : at
}
export const iso = (at: number): string => new Date(at).toISOString()
/** The first line of a commit's message. */
const headline = (v: unknown): string => (typeof v === 'string' ? v : '').split('\n')[0].trim()

// ── The worker: who is signed in, and what its agents do ────────────────────

export type SignIn = 'in' | 'out' | 'waiting' | 'expired' | 'error'

export interface Agent {
  handoff: string
  environmentId: string | null
  session: string | null
  state: 'starting' | 'working' | 'asks' | 'stalled' | 'done' | 'stopped'
  question: string | null
  since: number | null
}

export interface Team {
  id: string
  name: string
}

/** A project's folder on this computer. */
export interface Folder {
  projectId: string
  path: string
}

export interface Look {
  sign: SignIn
  /** Signed in with an environment's key: it opens that environment and nothing else. */
  key: boolean
  /** The worker's functions a screen may use, so that none is found by calling it. */
  can: ReadonlySet<string>
  who: string | null
  teams: readonly Team[]
  agents: readonly Agent[]
  /** The folders of the projects this computer has, the ones that are gone left out. */
  folders: readonly Folder[]
  /** The environment the worker's own page works in: some of its functions take no other. Never changed here. */
  inUse: { projectId: string; environmentId: string | null } | null
  /** The code of the browser's sign-in, while one waits. */
  code: { code: string; url: string } | null
}

const SIGN: Record<string, SignIn> = {
  connected: 'in',
  signed_out: 'out',
  waiting: 'waiting',
  expired: 'expired',
  error: 'error',
}
const PHASE: Record<string, Agent['state']> = {
  starting: 'starting',
  waiting: 'working',
  working: 'working',
  waiting_for_you: 'asks',
  stalled: 'stalled',
  done: 'done',
  stopped: 'stopped',
}

export function readLook(raw: unknown): Look {
  const o = obj(raw) ?? {}
  const c = obj(o.connection) ?? {}
  const project = obj(o.project)
  const projectId = str(obj(project?.cloud_project)?.id)
  const device = obj(c.device)
  const user = obj(c.user)
  const folders = each(o.recent_projects, (p) => {
    const [id, path] = [str(p.cloud_project_id), str(p.path)]
    return id && path && p.missing !== true ? { projectId: id, path } : null
  })
  const here = str(project?.path)
  if (projectId && here && o.project_missing !== true) folders.unshift({ projectId, path: here })
  const code = str(device?.user_code)
  const url = str(device?.verification_uri)
  return {
    sign: SIGN[String(c.status)] ?? 'out',
    key: c.method === 'api_key',
    can: new Set(list(o.can).flatMap((f) => str(f) ?? [])),
    who: str(user?.name) ?? str(user?.email),
    teams: each(c.teams, (t) => {
      const id = str(t.id)
      return id ? { id, name: str(t.name) ?? 'A team' } : null
    }),
    agents: each(o.agents, (a) => {
      const handoff = str(a.handoff_id)
      return handoff
        ? {
            handoff,
            environmentId: str(a.environment_id),
            session: str(a.session_id),
            state: PHASE[String(a.state)] ?? 'working',
            question: str(a.question),
            since: time(a.last_activity_at) ?? time(a.started_at),
          }
        : null
    }),
    folders,
    inUse: projectId ? { projectId, environmentId: str(obj(project?.environment)?.id) } : null,
    code: code && url ? { code, url } : null,
  }
}

// ── Deployments ─────────────────────────────────────────────────────────────

export type DeployStatus = 'queued' | 'in_progress' | 'needs_action' | 'ready' | 'failed' | 'replaced' | 'canceled'
const DEPLOY: readonly DeployStatus[] = [
  'queued',
  'in_progress',
  'needs_action',
  'ready',
  'failed',
  'replaced',
  'canceled',
]
export type StageStatus = 'pending' | 'running' | 'passed' | 'failed' | 'skipped' | 'canceled'
const STAGE: readonly StageStatus[] = ['pending', 'running', 'passed', 'failed', 'skipped', 'canceled']

export interface Stage {
  name: string
  status: StageStatus
  /** `3/5`: how many of it are done. */
  detail: string | null
  startedAt: number | null
  finishedAt: number | null
}

/** A version sent to an environment. */
export interface Deployment {
  id: string
  number: number
  type: string
  status: DeployStatus
  /** It serves now. */
  current: boolean
  detail: string | null
  sha: string | null
  branch: string | null
  /** The commit's first line; empty for code sent without one. */
  message: string
  /** Its code was sent by the team's CI: there is no commit to deploy again. */
  uploaded: boolean
  rollbackOf: string | null
  replacedBy: string | null
  by: string | null
  /** The key that sent it, when no person did. */
  byKey: string | null
  stages: readonly Stage[]
  /** Where it failed: iii cloud's own words. */
  failure: { stage: string; worker: string | null; code: string; hint: string; next: string | null } | null
  /** What blocks it until a person answers. */
  asks: readonly { code: string; name: string | null }[]
  createdAt: number
  startedAt: number | null
  finishedAt: number | null
}

export function readDeployment(raw: unknown): Deployment | null {
  const o = obj(raw)
  const id = str(o?.id)
  const number = num(o?.number)
  const status = among(o?.status, DEPLOY)
  const createdAt = time(o?.created_at)
  if (!o || !id || number === null || !status || createdAt === null) return null
  const commit = obj(o.commit)
  const error = obj(o.error)
  return {
    id,
    number,
    type: str(o.type) ?? 'push',
    status,
    current: o.current === true,
    detail: str(o.status_detail),
    sha: str(commit?.sha),
    branch: str(commit?.branch),
    message: headline(commit?.message),
    uploaded: obj(o.source)?.kind === 'upload',
    rollbackOf: str(o.rollback_of),
    replacedBy: str(o.replaced_by),
    by: str(obj(o.triggered_by)?.user_id),
    byKey: str(obj(o.triggered_by)?.api_key_name),
    stages: each(o.stages, (s) => {
      const [name, status] = [str(s.name), among(s.status, STAGE)]
      return name && status
        ? { name, status, detail: str(s.detail), startedAt: time(s.started_at), finishedAt: time(s.finished_at) }
        : null
    }),
    failure: error
      ? {
          stage: str(error.stage) ?? '',
          worker: str(error.worker),
          code: str(error.code) ?? '',
          hint: str(error.hint) ?? '',
          next: str(error.action),
        }
      : null,
    asks: each(o.plan_issues, (i) => {
      const code = str(i.code)
      const at = obj(i.location)
      const named = str(at?.setting) ?? str(at?.resource) ?? str(at?.path)
      return code && i.severity === 'block' ? { code, name: named && (named.split(/[/.]/).pop() ?? named) } : null
    }),
    createdAt,
    startedAt: time(o.started_at),
    finishedAt: time(o.finished_at),
  }
}

/** Newest first, each once. */
export const readDeployments = (raw: unknown): Deployment[] => {
  const all = each(obj(raw)?.deployments, readDeployment)
  const byId = new Map(all.map((d) => [d.id, d]))
  return [...byId.values()].sort((a, b) => b.number - a.number)
}

/** How an environment delivered over 30 days, by iii cloud's own count. Times in ms. */
export interface Stats {
  live: number
  failed: number
  /** How many failed at each stage, the ones with none left out. */
  failedAt: readonly { stage: string; count: number }[]
  usual: number | null
  /** From a failure to the version that fixed it. */
  fixedIn: number | null
}
export function readStats(raw: unknown): Stats | null {
  const s = obj(obj(raw)?.summary)
  const counts = obj(s?.counts)
  if (!s || !counts) return null
  const median = (v: unknown) => {
    const seconds = num(obj(v)?.median_seconds)
    return seconds === null ? null : seconds * 1000
  }
  return {
    live: count(counts.ready),
    failed: count(counts.failed),
    failedAt: Object.entries(obj(s.failed_at) ?? {}).flatMap(([stage, n]) =>
      count(n) ? [{ stage, count: count(n) }] : [],
    ),
    usual: median(s.duration),
    fixedIn: median(s.recovery),
  }
}

/** What is different between two versions (`iii-cloud::version::changes`). */
export interface Changes {
  commits: readonly Commit[]
  /** What going from one to the other takes away. */
  undone: readonly Commit[]
  files: readonly {
    path: string
    was: string | null
    status: 'added' | 'changed' | 'removed' | 'moved'
    added: number | null
    removed: number | null
    /** It holds secrets by its name: never opened. */
    secret: boolean
    workers: readonly string[]
  }[]
  settings: readonly {
    container: string | null
    key: string
    before: string | null
    after: string | null
    hidden: boolean
  }[]
  cut: boolean
}
export function readChanges(raw: unknown): Changes | null {
  const o = obj(raw)
  if (!o || !Array.isArray(o.files)) return null
  const commits = (v: unknown): Commit[] =>
    each(v, (c) => {
      const sha = str(c.sha)
      return sha ? { sha, message: headline(c.message), author: str(c.author) ?? '', at: time(c.at) } : null
    })
  return {
    commits: commits(o.commits),
    undone: commits(o.undone),
    files: each(o.files, (f) => {
      const path = str(f.path)
      return path
        ? {
            path,
            was: str(f.from_path),
            status: among(f.status, ['added', 'changed', 'removed', 'moved'] as const) ?? 'changed',
            added: num(f.added),
            removed: num(f.removed),
            secret: f.secret === true,
            workers: list(f.workers).flatMap((w) => str(w) ?? []),
          }
        : null
    }),
    settings: each(obj(o.compose)?.changes, (c) => {
      const key = str(c.key)
      return key
        ? { container: str(c.container), key, before: str(c.before), after: str(c.after), hidden: c.hidden === true }
        : null
    }),
    cut: o.cut === true,
  }
}

/** One file in two versions (`iii-cloud::version::file`). A text is null when there is none to show, and `why` says it. */
export interface FileSide {
  text: string | null
  why: 'binary' | 'absent' | 'secret' | null
  cut: boolean
}
export function readFile(raw: unknown): { from: FileSide; to: FileSide } | null {
  const o = obj(raw)
  const side = (v: unknown): FileSide | null => {
    const s = obj(v)
    const state = among(s?.state, ['text', 'binary', 'absent', 'secret'] as const)
    if (!state) return null
    return state === 'text'
      ? { text: typeof s?.text === 'string' ? s.text : '', why: null, cut: s?.cut === true }
      : { text: null, why: state, cut: false }
  }
  const [from, to] = [side(o?.from), side(o?.to)]
  return from && to ? { from, to } : null
}

// ── Every project of a team, in one reading ─────────────────────────────────

/** Requests and errors per stretch of time. */
export interface Bars {
  from: number
  every: number
  requests: readonly number[]
  errors: readonly number[]
  /** Of the timed ones: how many came back within 300 ms, per stretch; null where only the whole is known. */
  timed: readonly number[] | null
  quick: readonly number[] | null
  /** When iii cloud last read its counters; null: it never did. */
  asOf: number | null
}

export interface Env {
  id: string
  name: string
  teamId: string
  projectId: string
  project: string
  production: boolean
  branch: string | null
  status: 'active' | 'stopped' | 'deleting'
  url: string | null
  /** Its last start failed, and iii cloud gave up or tries again. */
  startFailure: { retrying: boolean } | null
  /** Only an owner of the team starts it again. */
  ownerOnly: boolean
  starting: boolean
  health: { status: 'healthy' | 'degraded' | 'down' | 'stopped'; at: number | null; looping: readonly string[] } | null
  /** What serves. */
  current: Deployment | null
  /** The newest, when it is not the one that serves. */
  latest: Deployment | null
  bars: Bars
}

export interface Project {
  id: string
  name: string
  teamId: string
  repository: string | null
  createdAt: number
  envs: readonly Env[]
}

export interface Summary {
  team: Team
  at: number | null
  projects: readonly Project[]
}

function readSeries(raw: unknown, from: number, every: number, asOf: number | null): Bars {
  const o = obj(raw)
  const requests = list(o?.requests).map(count)
  const errors = list(o?.errors).map(count)
  return { from, every, requests, errors: requests.map((_, i) => errors[i] ?? 0), timed: null, quick: null, asOf }
}

export function readSummary(raw: unknown, team: Team): Summary | null {
  const o = obj(raw)
  const from = time(o?.since)
  const every = num(o?.step_seconds)
  if (!o || !Array.isArray(o.projects) || from === null || !every) return null
  const asOf = time(o.as_of)
  return {
    team,
    at: asOf,
    projects: each(o.projects, (p) => {
      const id = str(p.id)
      const name = str(p.name)
      if (!id || !name) return null
      return {
        id,
        name,
        teamId: team.id,
        repository: str(obj(p.repository)?.full_name),
        createdAt: time(p.created_at) ?? 0,
        envs: each(p.environments, (e) => {
          const [envId, envName] = [str(e.id), str(e.name)]
          if (!envId || !envName) return null
          const health = obj(e.health)
          const status = among(health?.status, ['healthy', 'degraded', 'down', 'stopped'] as const)
          const failure = obj(e.start_failure)
          return {
            id: envId,
            name: envName,
            teamId: team.id,
            projectId: id,
            project: name,
            production: e.production === true,
            branch: str(e.branch),
            status: among(e.status, ['active', 'stopped', 'deleting'] as const) ?? 'active',
            url: str(e.url),
            startFailure: failure ? { retrying: failure.retrying === true } : null,
            ownerOnly: obj(e.stopped_for) !== null,
            starting: e.starting === true,
            health:
              health && status
                ? {
                    status,
                    at: time(health.checked_at),
                    looping: list(health.crashlooping).flatMap((w) => str(w) ?? []),
                  }
                : null,
            current: readDeployment(e.current),
            latest: readDeployment(e.latest),
            bars: readSeries(e.traffic, from, every * 1000, asOf),
          }
        }),
      }
    }),
  }
}

/** One environment's day, by the quarter of an hour. */
export function readTraffic(raw: unknown): Bars | null {
  const o = obj(raw)
  const from = time(o?.since)
  const every = num(o?.step_seconds)
  if (!o || from === null || !every || !Array.isArray(o.buckets)) return null
  const rows = o.buckets.map((b) => obj(b) ?? {})
  return {
    from,
    every: every * 1000,
    requests: rows.map((b) => count(b.requests)),
    errors: rows.map((b) => count(b.errors)),
    timed: rows.map((b) => count(b.timed)),
    quick: rows.map((b) => count(b.under_300ms)),
    asOf: time(o.as_of),
  }
}

// ── One environment ─────────────────────────────────────────────────────────

export interface HealthEvent {
  at: number
  type: 'restart' | 'crashloop' | 'scale' | 'engine_restart'
  group: string | null
  worker: string | null
  detail: string
}
export interface Vitals {
  at: number | null
  status: 'healthy' | 'degraded' | 'down' | 'stopped'
  engine: string
  workers: readonly { group: string; worker: string; ready: boolean; restarts: number; looping: boolean }[]
  /** Newest first. */
  events: readonly HealthEvent[]
}

export function readVitals(raw: unknown): Vitals | null {
  const o = obj(raw)
  const status = among(o?.status, ['healthy', 'degraded', 'down', 'stopped'] as const)
  if (!o || !status) return null
  return {
    at: time(o.checked_at),
    status,
    engine: str(o.engine) ?? '',
    workers: each(o.workers, (w) => {
      const worker = str(w.worker)
      return worker
        ? {
            group: str(w.group) ?? '',
            worker,
            ready: w.ready === true,
            restarts: count(w.restarts),
            looping: w.crashloop === true,
          }
        : null
    }),
    events: each(o.events, (e) => {
      const at = time(e.at)
      const type = among(e.type, ['restart', 'crashloop', 'scale', 'engine_restart'] as const)
      return at !== null && type
        ? { at, type, group: str(e.group), worker: str(e.worker), detail: str(e.detail) ?? '' }
        : null
    }).sort((a, b) => b.at - a.at),
  }
}

/** The memory of a group's machine, by the name of its size. */
const MIB: Record<string, number> = { '0.25x': 500, '0.5x': 1024, '1x': 2048, '2x': 4096, '4x': 8192 }

export interface Group {
  name: string
  workers: readonly string[]
  /** null: a size this version of the app doesn't know. */
  limit: number | null
  replicas: number
}

export const readGroups = (raw: unknown): Group[] =>
  each(obj(raw)?.groups, (g) => {
    const name = str(g.name)
    const size = str(g.effective_size) ?? str(g.size)
    const workers = Array.isArray(g.current_workers) ? g.current_workers : g.workers
    return name
      ? {
          name,
          workers: list(workers).flatMap((w) => str(w) ?? []),
          limit: size && MIB[size] ? MIB[size] * 1024 * 1024 : null,
          replicas: count(g.replicas),
        }
      : null
  })

/** A group's memory, one machine's: null where it wasn't read. */
export interface Usage {
  every: number
  groups: readonly { name: string; points: readonly { at: number; memory: number | null }[] }[]
}

export function readUsage(raw: unknown): Usage | null {
  const o = obj(raw)
  const every = num(o?.step_seconds)
  if (!o || !every) return null
  return {
    every: every * 1000,
    groups: each(o.groups, (g) => {
      const name = str(g.name)
      return name
        ? {
            name,
            points: each(g.points, (p) => {
              const at = time(p.at)
              return at === null ? null : { at, memory: num(p.replica_memory_bytes) }
            }).sort((a, b) => a.at - b.at),
          }
        : null
    }),
  }
}

export type Level = 'debug' | 'info' | 'warn' | 'error'
const LEVELS: readonly Level[] = ['debug', 'info', 'warn', 'error']

export interface Line {
  at: number
  level: Level
  worker: string | null
  text: string
}
export const readLines = (raw: unknown): Line[] =>
  each(obj(raw)?.lines, (l) => {
    const at = time(l.time)
    const text = str(l.message)
    return at !== null && text
      ? { at, level: among(l.level, LEVELS) ?? 'info', worker: str(l.worker) ?? str(l.source), text }
      : null
  })

/** Log lines that say the same thing, once (`iii-cloud::logs::said`). */
export interface Said {
  id: string
  /** The sentence, its holes filled with the commonest value. */
  text: string
  worker: string | null
  level: Level
  count: number
  first: number | null
  last: number | null
  /** Against the version it is compared with; `unknown`: what came before that one couldn't be read whole. */
  state: 'new' | 'more' | 'same' | 'gone' | 'unknown'
}
export interface SaidPage {
  /** It wasn't read to its beginning: what is here is of the time after `at`. */
  capped: { at: number | null; why: string } | null
  groups: readonly Said[]
}

export function readSaid(raw: unknown): SaidPage | null {
  const o = obj(raw)
  if (!o || !Array.isArray(o.groups)) return null
  const capped = obj(o.capped)
  return {
    capped: capped && { at: time(capped.at), why: str(capped.message) ?? '' },
    groups: each(o.groups, (g) => {
      const [id, say] = [str(g.id), str(g.say)]
      if (!id || !say) return null
      const holes = list(g.holes).map((h) => {
        const [first] = list(obj(h)?.values)
        return str(obj(first)?.value) ?? '…'
      })
      return {
        id,
        text: say.replace(/\{(\d+)\}/g, (_, i) => holes[Number(i)] ?? '…'),
        worker: str(g.worker) ?? str(g.source),
        level: among(g.level, LEVELS) ?? 'info',
        count: count(g.count),
        first: time(g.first),
        last: time(g.last),
        state: among(g.state, ['new', 'more', 'same', 'gone', 'unknown'] as const) ?? 'unknown',
      }
    }),
  }
}

/** How many problems the log had, per stretch. */
export interface Problems {
  from: number
  every: number
  warn: readonly number[]
  error: readonly number[]
}
export function readHistogram(raw: unknown): Problems | null {
  const o = obj(raw)
  const every = num(o?.step_seconds)
  const rows = each(o?.buckets, (b) => {
    const at = time(b.start)
    return at === null ? null : { at, warn: count(b.warn), error: count(b.error) }
  })
  if (!every) return null
  return { from: rows[0]?.at ?? 0, every: every * 1000, warn: rows.map((r) => r.warn), error: rows.map((r) => r.error) }
}

export interface Commit {
  sha: string
  message: string
  author: string
  at: number | null
}
/** The newest commits of an environment's branch, newest first: at most 30. */
export const readCommits = (raw: unknown): Commit[] =>
  each(obj(raw)?.commits, (c) => {
    const sha = str(c.sha)
    return sha ? { sha, message: headline(c.message), author: str(c.author) ?? '', at: time(c.committed_at) } : null
  })

/** Somebody's change, in iii cloud's own words. */
export interface Act {
  id: string
  at: number
  who: string
  person: string | null
  environmentId: string | null
  type: string
  summary: string
}
export const readActivity = (raw: unknown): Act[] =>
  each(obj(raw)?.entries ?? obj(raw)?.activity, (a) => {
    const [id, at] = [str(a.id), time(a.at)]
    const actor = obj(a.actor)
    return id && at !== null
      ? {
          id,
          at,
          who: str(actor?.name) ?? 'Somebody',
          person: actor?.type === 'user' ? str(actor.id) : null,
          environmentId: str(a.environment_id),
          type: str(a.type) ?? '',
          summary: str(a.summary) ?? '',
        }
      : null
  })

/** What going back brings back, and what it leaves, in iii cloud's words. */
export interface Preview {
  returns: readonly string[]
  stays: readonly string[]
  effects: readonly string[]
  /** What happens to a version that waits its turn. */
  queue: string | null
}
export function readPreview(raw: unknown): Preview | null {
  const o = obj(raw)
  if (!o) return null
  const words = (v: unknown) => list(v).flatMap((s) => str(s) ?? [])
  return { returns: words(o.returns), stays: words(o.stays), effects: words(o.side_effects), queue: str(o.queue) }
}

/** An agent's work, across environments (`iii-cloud::handoffs`). */
export const readHandoffs = (raw: unknown): Agent[] =>
  each(Array.isArray(raw) ? raw : obj(raw)?.handoffs, (h) => {
    const handoff = str(h.id) ?? str(h.handoff_id)
    const question = h.question
    return handoff
      ? {
          handoff,
          environmentId: str(h.environment_id) ?? str(obj(h.environment)?.id),
          session: str(h.session_id),
          state: PHASE[String(h.state)] ?? 'working',
          question: str(question) ?? str(obj(question)?.text),
          since: time(h.last_activity_at) ?? time(h.at) ?? time(h.started_at),
        }
      : null
  })
