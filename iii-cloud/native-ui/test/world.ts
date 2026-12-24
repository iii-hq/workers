/**
 * Acme's four projects as iii cloud answers them, on Friday 18 December 2026
 * at 15:12 in São Paulo: the world of the approved boards. courier's tracker
 * runs out of memory since #57, support's #88 waits for a value, shop's #214
 * is going live and staging is ahead of it, docs is a site of files.
 * Everything here is made up.
 */

import { clockOf, older, previewOf, STAGES, saidOf, statsOf } from './history'

export type Json = Record<string, unknown>

export const MINUTE = 60_000
export const HOUR = 60 * MINUTE
/** A time on São Paulo's clock, three hours behind UTC all year: day 0 is Friday 18 December 2026. */
export const at = (day: number, hour = 0, minute = 0, second = 0): number =>
  Date.UTC(2026, 11, 18 + day, hour + 3, minute, second)
export const NOW = at(0, 15, 12)
export const iso = (t: number): string => new Date(t).toISOString()

const QUARTER = 15 * MINUTE
/** The day that was counted: it ends with the quarter being counted. */
export const DAY_FROM = at(-1, 15, 15)

export const TEAM = { id: 'team-acme', name: 'Acme', slug: 'acme', role: 'owner' }

const PEOPLE: Record<string, string> = { Ana: 'user-ana', Leo: 'user-leo', Mira: 'user-mira' }

// ── Versions ────────────────────────────────────────────────────────────────

export interface Ship {
  n: number
  env: string
  /** When it was asked for, and how long it took; none for one that isn't over. */
  asked: number
  took?: number
  by: string
  sha: string
  message: string
  status?: string
  /** The stage it is at, or stopped at. */
  stage?: number
  current?: boolean
  more?: Json
}

export function deployment(s: Ship): Json {
  const status = s.status ?? 'ready'
  const over = s.took !== undefined ? s.asked + s.took * 1000 : null
  // What a failure took is what came before it, and the stage it stopped at.
  const clock = clockOf(status === 'ready' ? (s.took ?? null) : null)
  const at = s.stage ?? (status === 'ready' ? STAGES.length : 0)
  return {
    id: `dep-${s.env}-${s.n}`,
    number: s.n,
    environment_id: s.env,
    type: 'push',
    status,
    status_detail: null,
    current: s.current === true,
    source: { kind: 'commit' },
    commit: { sha: s.sha, branch: 'main', message: `${s.message}\n\nWith more words.` },
    ci: null,
    stages: STAGES.map((name, i) => ({
      name,
      status:
        i < at
          ? 'passed'
          : i > at || status === 'needs_action'
            ? 'pending'
            : status === 'failed'
              ? 'failed'
              : 'running',
      detail: name === 'workers' && i === at && status === 'in_progress' ? '3/5' : null,
      started_at: i <= at ? iso(s.asked + clock[i][0]) : null,
      finished_at:
        i < at ? iso(s.asked + clock[i][1]) : i === at && status === 'failed' && over !== null ? iso(over) : null,
    })),
    plan_issues: [],
    error: null,
    rollback_of: null,
    replaced_by: null,
    triggered_by: { user_id: PEOPLE[s.by] ?? null, api_key_id: null, api_key_name: null },
    created_at: iso(s.asked),
    started_at: status === 'queued' ? null : iso(s.asked),
    finished_at: over === null ? null : iso(over),
    ...s.more,
  }
}

const SHIPS: Ship[] = [
  {
    n: 214,
    env: 'shop-prod',
    asked: at(0, 15, 9, 5),
    by: 'Ana',
    sha: '8f3c1aa',
    message: 'Retry warehouse-api with backoff',
    status: 'in_progress',
    stage: 4,
  },
  {
    n: 212,
    env: 'shop-prod',
    asked: at(-1, 16, 20),
    took: 236,
    by: 'Ana',
    sha: '51ad9c0',
    message: 'Split the address form',
    current: true,
  },
  {
    n: 209,
    env: 'shop-prod',
    asked: at(-1, 11, 2),
    took: 71,
    by: 'Ana',
    sha: '0c6e8b3',
    message: 'Split the address form',
    status: 'failed',
    stage: 1,
    more: { error: { stage: 'build', worker: 'site', code: 'BUILD_FAILED', hint: 'site did not build', action: null } },
  },
  {
    n: 208,
    env: 'shop-prod',
    asked: at(-2, 17, 30),
    took: 228,
    by: 'Leo',
    sha: 'aa41c7d',
    message: 'Faster product page',
  },
  {
    n: 213,
    env: 'shop-stg',
    asked: at(0, 14, 27),
    took: 214,
    by: 'Mira',
    sha: 'b27e0d4',
    message: 'Round the totals',
    current: true,
  },
  {
    n: 210,
    env: 'shop-stg',
    asked: at(-1, 18, 5),
    took: 222,
    by: 'Mira',
    sha: '77ac215',
    message: 'Gift cards, first cut',
  },
  {
    n: 211,
    env: 'shop-dev',
    asked: at(0, 9, 40),
    took: 231,
    by: 'Mira',
    sha: 'e90b3f7',
    message: 'Gift cards, second cut',
    current: true,
  },
  {
    n: 88,
    env: 'supp-prod',
    asked: at(0, 14, 48),
    by: 'Ana',
    sha: 'd07b9e4',
    message: 'Add voice notes to the inbox',
    status: 'needs_action',
    more: {
      plan_issues: [
        {
          code: 'SECRET_MISSING',
          severity: 'block',
          kind: 'resolve_here',
          location: { file: 'worker-compose.yaml', path: 'containers.inbox.environment.CHAT_WEBHOOK_SECRET' },
        },
      ],
    },
  },
  {
    n: 87,
    env: 'supp-prod',
    asked: at(-2, 10, 15),
    took: 142,
    by: 'Leo',
    sha: '9be1170',
    message: 'New signature for 2027',
    current: true,
  },
  {
    n: 86,
    env: 'supp-stg',
    asked: at(-3, 15, 5),
    took: 139,
    by: 'Leo',
    sha: '9be1170',
    message: 'New signature for 2027',
    current: true,
  },
  {
    n: 57,
    env: 'cour-prod',
    asked: at(0, 13, 51),
    took: 176,
    by: 'Leo',
    sha: 'c41d9e2',
    message: 'Keep the route history in memory',
    current: true,
  },
  {
    n: 56,
    env: 'cour-prod',
    asked: at(-1, 17, 42),
    took: 171,
    by: 'Mira',
    sha: '3a90f61',
    message: 'Show the courier’s photo',
  },
  {
    n: 55,
    env: 'cour-stg',
    asked: at(-2, 14, 15),
    took: 168,
    by: 'Leo',
    sha: '3a90f61',
    message: 'Show the courier’s photo',
    current: true,
  },
  {
    n: 31,
    env: 'docs-prod',
    asked: at(-4, 16, 15),
    took: 44,
    by: 'Mira',
    sha: '5c2f7aa',
    message: 'How to send a gift card',
    current: true,
  },
]

/** The branch of staging, newest first: what production of shop lacks comes before #212's commit. */
const COMMITS: Record<string, [string, string, string][]> = {
  'shop-stg': [
    ['b27e0d4', 'Round the totals', 'Mira'],
    ['8f3c1aa', 'Retry warehouse-api with backoff', 'Ana'],
    ['e90b3f7', 'Gift cards, second cut', 'Mira'],
    ['77ac215', 'Gift cards, first cut', 'Mira'],
    ['41b0e9d', 'Show what a card is worth', 'Mira'],
    ['51ad9c0', 'Split the address form', 'Ana'],
    ['aa41c7d', 'Faster product page', 'Leo'],
  ],
  'cour-prod': [
    ['c41d9e2', 'Keep the route history in memory', 'Leo'],
    ['3a90f61', 'Show the courier’s photo', 'Mira'],
  ],
  'supp-prod': [
    ['d07b9e4', 'Add voice notes to the inbox', 'Ana'],
    ['9be1170', 'New signature for 2027', 'Leo'],
  ],
  'docs-prod': [['5c2f7aa', 'How to send a gift card', 'Mira']],
}

// ── The day ─────────────────────────────────────────────────────────────────

const noise = (seed: number, i: number): number => {
  const x = Math.sin(i * 12.9898 + seed * 78.233) * 43758.5453
  return x - Math.floor(x)
}
/** How busy it is at its busiest, a seed, and the share that fails in some quarters. */
const BUSY: Record<string, { peak: number; seed: number; fails?: Record<number, number> }> = {
  'cour-prod': { peak: 1240, seed: 7, fails: { 91: 0.052, 92: 0.081, 93: 0.094, 94: 0.088, 95: 0.101 } },
  'shop-prod': { peak: 4180, seed: 3, fails: { 78: 0.012, 79: 0.031, 80: 0.044, 81: 0.018 } },
  'shop-stg': { peak: 96, seed: 15 },
  'shop-dev': { peak: 38, seed: 9 },
  'supp-prod': { peak: 310, seed: 11 },
  'supp-stg': { peak: 24, seed: 21 },
}
export interface Quarter {
  requests: number
  errors: number
}
export function dayOf(env: string): Quarter[] {
  const busy = BUSY[env]
  return Array.from({ length: 96 }, (_, i) => {
    if (!busy) return { requests: 0, errors: 0 }
    const hour = (15.25 + i / 4) % 24
    const hill = (center: number, wide: number) =>
      [hour, hour + 24, hour - 24].reduce((a, h) => a + Math.exp(-((h - center) ** 2) / (2 * wide * wide)), 0)
    const shape = 0.06 + 0.7 * hill(12.6, 1.8) + 0.95 * hill(20, 1.8) + 0.4 * hill(16, 2.2)
    const requests = Math.round(busy.peak * shape * (0.9 + 0.2 * noise(busy.seed, i)) * (i === 95 ? 0.8 : 1))
    return { requests, errors: Math.round(requests * (busy.fails?.[i] ?? 0)) }
  })
}
/** Seven days by two hours, up to now: each day like the last one. */
function week(day: Quarter[]): Json {
  const two = 2 * HOUR
  const until = Math.floor(NOW / two) * two + two
  const from = until - 84 * two
  return {
    period: '7d',
    step_seconds: two / 1000,
    since: iso(from),
    as_of: day.some((q) => q.requests) ? iso(NOW - 2 * MINUTE) : null,
    buckets: Array.from({ length: 84 }, (_, i) => {
      const start = from + i * two
      const into = Math.floor(((start - DAY_FROM) % (24 * HOUR)) / QUARTER)
      const of = Array.from({ length: 8 }, (_, q) => day[(into + q + 960) % 96] ?? { requests: 0, errors: 0 })
      const today = start >= DAY_FROM
      return {
        start: iso(start),
        requests: of.reduce((a, q) => a + q.requests, 0),
        errors: today ? of.reduce((a, q) => a + q.errors, 0) : Math.round(of[0].requests / 900),
        timed: 0,
        under_100ms: 0,
        under_300ms: 0,
        under_1200ms: 0,
        under_5s: 0,
      }
    }),
  }
}
const traffic = (day: Quarter[], w: World): Json => ({
  period: '24h',
  step_seconds: 900,
  since: iso(sinceOf(w)),
  as_of: day.some((q) => q.requests) ? iso(w.day?.asOf ?? NOW - 2 * MINUTE) : null,
  buckets: day.map((q, i) => ({
    start: iso(sinceOf(w) + i * QUARTER),
    requests: q.requests,
    errors: q.errors,
    timed: q.requests,
    under_100ms: Math.round(q.requests * (q.errors ? 0.31 : 0.6)),
    under_300ms: Math.round(q.requests * (q.errors ? 0.55 : 0.93)),
    under_1200ms: Math.round(q.requests * 0.98),
    under_5s: q.requests,
  })),
})
const series = (day: Quarter[]): Json => {
  const hours = Array.from({ length: 24 }, (_, h) => day.slice(h * 4, h * 4 + 4))
  const sum = (of: Quarter[], k: keyof Quarter) => of.reduce((a, q) => a + q[k], 0)
  return {
    requests: hours.map((h) => sum(h, 'requests')),
    errors: hours.map((h) => sum(h, 'errors')),
    timed: sum(day, 'requests'),
    under_100ms: 0,
    under_300ms: 0,
    under_1200ms: 0,
    under_5s: 0,
  }
}

/** tracker dies as its memory fills: 14:10 is the first time. */
export const DEATHS = [at(0, 14, 10), at(0, 14, 21), at(0, 14, 33), at(0, 14, 44), at(0, 14, 55), at(0, 15, 6)]
const GIB = 1024 ** 3
function usage(env: string, w: World): Json {
  const from = NOW - 48 * HOUR
  const points = (level: (t: number, i: number) => number, size: number) =>
    Array.from({ length: 576 }, (_, i) => {
      const t = Math.ceil(from / (5 * MINUTE)) * 5 * MINUTE + i * 5 * MINUTE
      return { t, i }
    })
      .filter(({ t }) => t < NOW)
      .map(({ t, i }) => ({
        at: iso(t),
        cpu_millicores: 120,
        replica_cpu_millicores: 120,
        replica_memory_bytes: Math.round(level(t, i) * size),
        replicas: 1,
      }))
  const flat = (base: number) => (_: number, i: number) => base + (noise(base * 100, i) - 0.5) * 0.04
  const climbing = (t: number, i: number) => {
    const live = (w.deaths[0] ?? DEATHS[0]) - 16 * MINUTE
    if (t < live || (w.calm !== null && t >= w.calm)) return flat(0.4)(t, i)
    const born = [live, ...w.deaths].filter((d) => d <= t).pop() as number
    return Math.min(0.99, 0.4 + ((t - born) / (11 * MINUTE)) * 0.6)
  }
  const groups =
    env === 'cour-prod'
      ? [
          { name: 'app', points: points(flat(0.46), GIB) },
          { name: 'live', points: points(climbing, GIB) },
        ]
      : [{ name: 'app', points: points(flat(0.47), GIB) }]
  return { step_seconds: 300, since: iso(from), groups }
}
const group = (name: string, workers: string[], size = '0.5x'): Json => ({
  name,
  workers,
  current_workers: workers,
  size,
  effective_size: size,
  replicas: { current: 1 },
})

// ── The board ───────────────────────────────────────────────────────────────

interface EnvSpec {
  id: string
  name: string
  production?: boolean
  branch: string
  status?: string
  url?: string | null
  looping?: string[]
  health?: string | null
  /** When iii cloud last looked at it. */
  looked?: number
  /** More of what the summary says. */
  more?: Json
}
interface ProjectSpec {
  id: string
  name: string
  repository?: string | null
  made: number
  envs: EnvSpec[]
}
const PROJECTS: ProjectSpec[] = [
  {
    id: 'courier',
    name: 'courier',
    made: at(-90),
    envs: [
      {
        id: 'cour-prod',
        name: 'production',
        production: true,
        branch: 'main',
        looping: ['tracker'],
        health: 'degraded',
        url: 'https://courier.acme.example',
      },
      { id: 'cour-stg', name: 'staging', branch: 'staging', status: 'stopped', health: 'stopped', url: null },
    ],
  },
  {
    id: 'support',
    name: 'support',
    made: at(-80),
    envs: [
      { id: 'supp-prod', name: 'production', production: true, branch: 'main' },
      { id: 'supp-stg', name: 'staging', branch: 'staging' },
    ],
  },
  {
    id: 'shop',
    name: 'shop',
    made: at(-70),
    envs: [
      { id: 'shop-prod', name: 'production', production: true, branch: 'main' },
      { id: 'shop-stg', name: 'staging', branch: 'staging' },
      { id: 'shop-dev', name: 'dev', branch: 'dev' },
    ],
  },
  {
    id: 'docs',
    name: 'docs',
    made: at(-60),
    envs: [{ id: 'docs-prod', name: 'production', production: true, branch: 'main' }],
  },
]

const LOG: [number, string, string, string][] = [
  [at(0, 15, 11, 51), 'api', 'info', 'GET /parcels/7731 200 in 84 ms'],
  [at(0, 15, 11, 44), 'tracker', 'warn', 'history grew 61 MiB in a minute, nothing was let go'],
  [at(0, 15, 6, 41), 'tracker', 'info', 'started, 0 routes'],
  [at(0, 15, 6, 12), 'iii', 'warn', 'tracker left, exit code 134, out of memory. Starting it again'],
  [at(0, 15, 6, 12), 'api', 'error', 'GET /parcels/7698/route 503, tracker did not answer'],
  [at(0, 15, 6, 11), 'tracker', 'error', 'Reached heap limit, JavaScript heap out of memory'],
  [at(0, 14, 10, 2), 'tracker', 'error', 'Reached heap limit, JavaScript heap out of memory'],
]

/** What iii cloud holds. A test changes it, and the next reading says so. */
export interface World {
  projects: ProjectSpec[]
  deployments: Record<string, Json[]>
  commits: Record<string, [string, string, string][]>
  days: Record<string, Quarter[]>
  activity: Json[]
  /** What was asked of machines since, as iii cloud writes it down in the same step. */
  did: Json[]
  /** When tracker died, and since when its memory stays low; null: it doesn't. */
  deaths: number[]
  calm: number | null
  /** When iii cloud last counted the requests of the team. */
  counted?: number
  /** Where it stands once it counted on: up to when, and by how many quarters its day moved since. */
  day?: { asOf: number; moved: number }
  /** How long the test has gone on, ms: iii cloud looks at each environment again meanwhile. */
  passed?: number
  /** Refuses a route whose path ends so: a status and the body of its error. */
  refused: Record<string, { status: number; code: string; message: string }>
  /** It makes the version it was asked for, and doesn’t say which one it is. */
  mute?: boolean
  /** What was asked to change, oldest first. */
  writes: { method: string; path: string; key: unknown; body: unknown }[]
}

const sinceOf = (w: World): number => DAY_FROM + (w.day?.moved ?? 0) * QUARTER

export function world(more: Partial<World> = {}): World {
  const deployments: Record<string, Json[]> = {}
  for (const s of [...SHIPS, ...older()]) (deployments[s.env] ??= []).push(deployment(s))
  return {
    projects: structuredClone(PROJECTS),
    deployments,
    commits: structuredClone(COMMITS),
    days: Object.fromEntries(PROJECTS.flatMap((p) => p.envs.map((e) => [e.id, dayOf(e.id)]))),
    did: [],
    activity: [
      act('a1', at(0, 15, 9), 'Ana', 'shop-prod', 'deployment.create', 'Started deployment 214 of f3c1a77.'),
      act('a2', at(0, 14, 48), 'Ana', 'supp-prod', 'deployment.create', 'Started deployment 88 of d07b9e4.'),
      act('a3', at(0, 14, 27), 'Mira', 'shop-stg', 'deployment.create', 'Started deployment 213 of b27e0d4.'),
      act('a4', at(0, 13, 51), 'Leo', 'cour-prod', 'deployment.create', 'Started deployment 57 of c41d9e2.'),
      act('a5', at(-1, 18, 30), 'Leo', 'cour-stg', 'environment.stop', 'Stopping staging.'),
    ],
    deaths: [...DEATHS],
    calm: null,
    refused: {},
    writes: [],
    ...more,
  }
}
/** The same on a day when nobody is needed: nothing fails, waits or is ahead. */
export function calm(): World {
  const w = world({ deaths: [], calm: at(0) })
  Object.assign(w.projects[0].envs[0], { looping: [], health: 'healthy' })
  w.days['cour-prod'] = w.days['cour-prod'].map((q) => ({ ...q, errors: 0 }))
  w.deployments['supp-prod'] = w.deployments['supp-prod'].filter((d) => d.number !== 88)
  w.deployments['shop-prod'] = w.deployments['shop-prod'].filter((d) => d.number !== 214 && d.number !== 209)
  // Staging and dev run what production runs.
  for (const id of ['shop-stg', 'shop-dev'])
    w.deployments[id][0].commit = structuredClone(w.deployments['shop-prod'][0].commit)
  return w
}
/** The same, and twenty-seven projects more, with three environments each. */
export function crowd(): World {
  const w = world()
  const [courier] = w.projects
  for (let i = 0; i < 27; i++) {
    const id = `p${String(i).padStart(2, '0')}`
    w.projects.push({
      ...structuredClone(courier),
      id,
      name: id,
      made: at(-50 + i),
      envs: ['production', 'staging', 'dev'].map((name) => ({
        id: `${id}-${name}`,
        name,
        production: name === 'production',
        branch: name,
      })),
    })
    for (const name of ['production', 'staging', 'dev']) {
      const env = `${id}-${name}`
      w.days[env] = structuredClone(w.days['shop-stg'])
      w.deployments[env] = [
        deployment({
          n: 4,
          env,
          asked: at(-3),
          took: 60,
          by: 'Leo',
          sha: 'abc1234',
          message: 'Start',
          current: true,
        }),
      ]
    }
  }
  return w
}
const act = (id: string, t: number, who: string, env: string, type: string, summary: string): Json => ({
  id,
  at: iso(t),
  actor: { type: 'user', id: PEOPLE[who], name: who },
  type,
  environment_id: env,
  summary,
})

const flatten = (w: World) => w.projects.flatMap((p) => p.envs.map((e) => ({ project: p, env: e })))

function summary(w: World): Json {
  return {
    period: '24h',
    step_seconds: 3600,
    since: iso(sinceOf(w)),
    as_of: iso(w.day?.asOf ?? w.counted ?? NOW - 2 * MINUTE),
    team: {},
    projects: w.projects.map((p) => ({
      id: p.id,
      name: p.name,
      endpoint_slug: p.name,
      repository:
        p.repository === null ? null : { id: 1, full_name: p.repository ?? `acme/${p.name}`, default_branch: 'main' },
      created_at: iso(p.made),
      needs: 0,
      traffic: {},
      environments: p.envs.map((e) => {
        const all = w.deployments[e.id] ?? []
        const current = all.find((d) => d.current) ?? null
        const [newest] = [...all].sort((a, b) => Number(b.number) - Number(a.number))
        const health = e.health === undefined ? 'healthy' : e.health
        return {
          id: e.id,
          name: e.name,
          production: e.production === true,
          branch: e.branch,
          deploy_trigger: 'push',
          status: e.status ?? 'active',
          url: e.url === undefined ? `https://${p.name}-${e.name}.acme.example` : e.url,
          start_failure: null,
          stopped_for: null,
          health: health && {
            status: health,
            checked_at: iso(e.looked ?? NOW - 10_000 + (w.passed ?? 0)),
            crashlooping: e.looping ?? [],
          },
          current,
          latest: newest && newest !== current ? newest : null,
          waiting: all.filter((d) => d.status === 'needs_action').length,
          needs: [],
          traffic: series(w.days[e.id] ?? []),
          ...e.more,
        }
      }),
    })),
  }
}

/** What iii cloud answers a path with; undefined: it has no such thing. */
function body(w: World, path: string, query: Json): unknown {
  if (path.endsWith('/projects/summary')) return summary(w)
  const activity = /\/projects\/([^/]+)\/activity$/.exec(path)
  if (activity) {
    const mine = new Set(w.projects.find((p) => p.id === activity[1])?.envs.map((e) => e.id))
    return { entries: [...w.did, ...w.activity].filter((a) => mine.has(String(a.environment_id))), next_cursor: null }
  }
  const found = /\/environments\/([^/]+)\/(.+)$/.exec(path)
  const spec = found && flatten(w).find((x) => x.env.id === found[1])
  if (!found || !spec) return undefined
  const [, id, what] = found
  const down = new Set(spec.env.looping ?? [])
  const all = w.deployments[id] ?? []
  const one = /^deployments\/([^/]+)(\/rollback)?$/.exec(what)
  if (what === 'deployments/stats') return statsOf(all)
  if (one) {
    const d = all.find((x) => x.id === one[1])
    return d && one[2] ? previewOf(d, all) : d
  }
  switch (what) {
    case 'traffic':
      return query.period === '7d' ? week(w.days[id] ?? []) : traffic(w.days[id] ?? [], w)
    case 'health':
      return {
        status: spec.env.health ?? 'healthy',
        checked_at: iso(NOW - 10_000),
        engine: 'ready',
        workers: (id === 'cour-prod' ? ['api', 'notify', 'tracker'] : ['api']).map((worker) => ({
          group: worker === 'tracker' ? 'live' : 'app',
          worker,
          ready: !down.has(worker),
          restarts: down.has(worker) ? w.deaths.length : 0,
          crashloop: down.has(worker),
        })),
        queues: [],
        events:
          id === 'cour-prod'
            ? w.deaths
                .map((t) => ({
                  at: iso(t),
                  type: 'crashloop',
                  group: 'live',
                  worker: 'tracker',
                  detail: 'tracker left, exit code 134, out of memory',
                }))
                .reverse()
            : [],
      }
    case 'deployments': {
      const from = Number(query.cursor ?? 0)
      const since = Date.parse(String(query.since ?? ''))
      const list = all
        .filter((d) => !(Date.parse(String(d.created_at)) < since))
        .sort((a, b) => Number(b.number) - Number(a.number))
      return {
        deployments: list.slice(from, from + 20),
        next_cursor: list.length > from + 20 ? String(from + 20) : null,
      }
    }
    case 'machines':
      return {
        status: 'running',
        groups:
          id === 'cour-prod' ? [group('app', ['api', 'notify']), group('live', ['tracker'])] : [group('app', ['api'])],
      }
    case 'machines/usage':
      return usage(id, w)
    case 'commits': {
      const list = w.commits[id]
      if (!list) return undefined
      return {
        commits: list.map(([sha, message, author], i) => ({ sha, message, author, committed_at: iso(NOW - i * HOUR) })),
      }
    }
    case 'logs': {
      if (query.deployment_id) {
        const d = all.find((x) => x.id === query.deployment_id)
        return { lines: d ? saidOf(d) : [], next_cursor: null }
      }
      const [since, until] = [Date.parse(String(query.since)), Date.parse(String(query.until))]
      const lines = id === 'cour-prod' ? LOG.filter(([t]) => t >= since && t < until) : []
      return {
        lines: lines.map(([t, worker, level, message]) => ({ time: iso(t), source: 'worker', worker, level, message })),
        next_cursor: null,
      }
    }
    case 'logs/histogram': {
      const since = Date.parse(String(query.since))
      const step = (Date.parse(String(query.until)) - since) / 24
      return {
        step_seconds: step / 1000,
        buckets: Array.from({ length: 24 }, (_, i) => {
          const [from, to] = [since + i * step, since + (i + 1) * step]
          const n = (level: string) =>
            id === 'cour-prod' ? LOG.filter(([t, , l]) => l === level && t >= from && t < to).length : 0
          return { start: iso(from), debug: 0, info: 9, warn: n('warn'), error: n('error') }
        }),
      }
    }
  }
  return undefined
}

/** Who asks: Leo's requests have a key that says so, and every other is of Ana, who is signed in here. */
export const whoAsks = (key: unknown): string => (String(key).startsWith('leo') ? 'Leo' : 'Ana')
/** By the end of the request: the entry's type and its sentence, where `$1` is a part of the address and `ENV` its environment. */
const WRITTEN: readonly [RegExp, string, string][] = [
  [/^POST machines\/groups\/(.+)\/restart$/, 'group.restart', 'Restarted group $1 of ENV.'],
  [/^PATCH machines\/groups\/(.+)$/, 'group.update', 'Changed group $1 of ENV.'],
  [/^POST machines\/engine\/restart$/, 'engine.restart', 'Restarted the engine of ENV.'],
  [/^POST machines\/start$/, 'environment.start', 'Asked to start ENV.'],
  [/^POST machines\/stop$/, 'environment.stop', 'Asked to stop ENV.'],
  [/^POST deployments\/.+-(\d+)\/cancel$/, 'deployment.cancel', 'Canceled deployment $1.'],
  [/^PATCH $/, 'environment.update', 'Changed the settings of ENV.'],
  [
    /^POST resources\/[^/]+\/rotate-credentials$/,
    'resource.rotate',
    'Started rotating the login of a database in ENV.',
  ],
  [/^DELETE variables\/(.+)$/, 'secret.delete', 'Deleted the secret $1 in ENV.'],
]
/** What iii cloud writes down of a change, in the same step: for a restart, a start and a stop the only place that shows them at once. */
export function writeDown(w: World, path: string, method = 'POST', key: unknown = null): void {
  const [, env, what = ''] = /\/environments\/([^/]+)(?:\/(.+))?$/.exec(path) ?? []
  const [form, type, says] = WRITTEN.find(([end]) => env && end.test(`${method} ${what}`)) ?? []
  if (!form || !type || !says) return
  const name = env.endsWith('prod') ? 'production' : 'staging'
  const who = whoAsks(key)
  w.did.unshift({
    id: `did-${w.did.length}`,
    // After what was set just now.
    at: iso(NOW + (w.did.length + 1) * 1000),
    actor: { type: 'user', id: `user-${who.toLowerCase()}`, name: who },
    type,
    environment_id: env,
    summary: `${method} ${what}`.replace(form, says).replace('ENV', name),
  })
}

/** iii cloud's answer to a request, as `iii-cloud::api` passes it through. */
export function answer(w: World, method: string, path: string, query: Json = {}, key?: unknown, sent?: unknown): Json {
  const refused = Object.entries(w.refused).find(([end]) => path.endsWith(end))?.[1]
  if (refused) return { status: refused.status, body: { error: { code: refused.code, message: refused.message } } }
  if (method !== 'GET') {
    const change = { method, path, key, body: sent ?? null }
    let made: Json = {}
    // As iii cloud: the same key is the same change.
    if (!w.writes.some((x) => x.key === key)) {
      w.writes.push(change)
      writeDown(w, path, method, key)
      const again = /\/environments\/([^/]+)\/deployments$/.exec(path)
      if (again) {
        const [, env] = again
        const all = w.deployments[env]
        const { commit: sha } = sent as { commit: string }
        const same = all.find((d) => (d.commit as Json).sha === sha)
        const known = Object.values(w.commits)
          .flatMap((c) => c ?? [])
          .find(([id]) => id === sha)
        made = deployment({
          n: Math.max(...all.map((d) => Number(d.number))) + 1,
          env,
          asked: NOW,
          by: whoAsks(key),
          sha,
          message: String((same?.commit as Json | undefined)?.message ?? known?.[1] ?? 'A commit').split('\n')[0],
          status: 'in_progress',
          stage: 1,
        })
        if (same?.status === 'needs_action')
          Object.assign(same, { status: 'replaced', replaced_by: w.mute ? null : made.id })
        all.unshift(made)
      }
      const back = /\/environments\/([^/]+)\/deployments\/([^/]+)\/rollback$/.exec(path)
      if (back) {
        const [, env, id] = back
        const all = w.deployments[env]
        const target = all.find((d) => d.id === id) as Json
        const number = Math.max(...all.map((d) => Number(d.number))) + 1
        const commit = target.commit as Json
        all.unshift(
          deployment({
            n: number,
            env,
            asked: NOW,
            by: whoAsks(key),
            sha: String(commit.sha),
            message: String(commit.message),
            status: 'in_progress',
            stage: 4,
            more: { type: 'rollback', rollback_of: id },
          }),
        )
      }
      const stop = /\/environments\/([^/]+)\/deployments\/([^/]+)\/cancel$/.exec(path)
      const stopped = stop && w.deployments[stop[1]].find((d) => d.id === stop[2])
      if (stopped) {
        stopped.status = 'canceled'
        stopped.finished_at = iso(NOW)
        for (const s of stopped.stages as Json[]) if (s.status === 'running') s.status = 'canceled'
      }
      const retry = /\/environments\/([^/]+)\/deployments\/([^/]+)\/retry$/.exec(path)
      if (retry) {
        const all = w.deployments[retry[1]]
        const same = all.find((d) => d.id === retry[2]) as Json
        const commit = same.commit as Json
        made = deployment({
          n: Math.max(...all.map((d) => Number(d.number))) + 1,
          env: retry[1],
          asked: NOW,
          by: whoAsks(key),
          sha: String(commit.sha),
          message: String(commit.message).split('\n')[0],
          status: 'in_progress',
          stage: 0,
          more: { type: 'retry' },
        })
        all.unshift(made)
      }
      const start = /\/environments\/([^/]+)\/machines\/start$/.exec(path)
      const env = start && flatten(w).find((x) => x.env.id === start[1])?.env
      if (env) {
        env.status = 'active'
        env.health = 'healthy'
      }
    }
    return { status: 202, body: w.mute ? {} : made }
  }
  const said = body(w, path, query)
  return said === undefined
    ? { status: 404, body: { error: { code: 'NOT_FOUND', message: 'There is no such thing.' } } }
    : { status: 200, body: said }
}

const CHECKOUT = { ahead: 0, changed_files: [], head: 'b27e0d4', branch: 'staging' }
const AUTO_FIX = false
const VARIABLES: Json[] = []

/** `iii-cloud::status` of somebody signed in, whose own page has shop in use. */
export const status = (more: Json = {}): Json => ({
  worker: { version: '0.2.20' },
  connection: {
    status: 'connected',
    method: 'browser',
    cloud_url: 'https://cloud.example',
    user: { id: 'user-ana', email: 'ana@acme.example', name: 'Ana' },
    teams: [TEAM],
    api_key: null,
    device: null,
    expires_at: null,
    error: null,
  },
  project: {
    path: '/home/ana/work/shop',
    repository: 'acme/shop',
    checkout: CHECKOUT,
    teams: [TEAM],
    cloud_project: { id: 'shop', name: 'shop' },
    environment: { id: 'shop-stg', name: 'staging', branch: 'staging', production: false },
    environments: [],
  },
  auto_fix: AUTO_FIX,
  deploys: [],
  secrets: [],
  variables: VARIABLES,
  recent_projects: [],
  agents: [],
  ...more,
})
