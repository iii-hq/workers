// The environment page's boards: manage-overview (dev with a passed check: the home's data) and env-page (Env1:
// dev serves #6, the folder has one commit it doesn't serve, #2 failed earlier).

import type { Deploy, Status } from '../types'
import { apiPath, type Board, base, DEPLOY_BASE, ENV, TEAM } from './base'
import { DEV as DEV_DEPLOYS, devDeploys, devList, devProject } from './deploys'
import { DEV, health, home, homeCloud, NEW_SHA } from './manage'

const DEV_CONSOLE = 'https://cloud.iii.dev/iii/registry/dev'

const manageOverview: Board = {
  status: home,
  context: { at: 'env', env: DEV.id },
  cloud: homeCloud,
}

/** dev on its own branch: serving #6, the folder on feat/search-rank one commit ahead, nothing uncommitted. */
export const envPageStatus: Status = {
  ...base,
  project: {
    ...devProject,
    checkout: {
      branch: 'feat/search-rank',
      head: NEW_SHA,
      changed_files: [],
      ahead: 1,
      not_served: [{ sha: NEW_SHA, message: 'Search: tweak weights' }],
    },
  },
  check: null,
  deploys: devDeploys,
}

const envPage: Board = {
  status: envPageStatus,
  context: { at: 'env', env: DEV_DEPLOYS.id },
  cloud: {
    [apiPath('/deployments')]: { deployments: [], next_cursor: null },
    [apiPath('/deployments', DEV_DEPLOYS.id)]: devList,
    [apiPath('/health', DEV_DEPLOYS.id)]: health,
  },
}

// Keyed by literal ids so `board('manage-overview')` type-checks.
export // ---- "Next: live deploys" (canvas boards 2, 3 and 4): the boards' own sample data, at the boards' own clock ----
// The page reads the time now, so a screenshot pins it to `WATCHING_AT` (boards 2 and 3) or `ELSEWHERE_AT` (board 4).
// The boards give one clock time for when a deployment started and went live (14:34 and 3 min 14 s of stages): the
// fixtures keep the board's time for both and put the durations in the stages.

const today = (h: number, m: number, s = 0) => {
  const d = new Date()
  d.setHours(h, m, s, 0)
  return d.toISOString()
}
export const WATCHING_AT = Date.parse(today(14, 40))
export const ELSEWHERE_AT = Date.parse(today(16, 12, 40))

const BRUNO = 'u-bruno'
/** A deployment's stages in a row from `from`; `ms` null: not started. */
const run = (from: string, steps: [name: string, status: string, detail: string | null, s: number | null][]) => {
  let at = Date.parse(from)
  return steps.map(([name, status, detail, s]) => {
    const started = s == null ? null : new Date(at).toISOString()
    at += (s ?? 0) * 1000
    return {
      name,
      status,
      detail,
      started_at: started,
      finished_at: status === 'passed' || status === 'failed' ? started && new Date(at).toISOString() : null,
    }
  })
}
const passed = (from: string, s: [number, number, number, number, number]) =>
  run(from, [
    ['validation', 'passed', null, s[0]],
    ['build', 'passed', null, s[1]],
    ['resources', 'passed', null, Math.round(s[2] * 0.4)],
    ['config_secrets', 'passed', null, s[2] - Math.round(s[2] * 0.4)],
    ['workers', 'passed', '11 of 11 ready', s[3]],
    ['routes_tls', 'passed', null, s[4]],
  ])

const SHAS = { 8: '5d0e3aa', 7: '4e1a9b2', 6: '9c04e7f', 5: '4e1a9b2', 3: 'a3f9c1d', 2: '86c49e1' }
const sha40 = (s: string) => `${s}${'a1b2c3d4e5f60718293a4b5c6d7e8f90'.repeat(2)}`.slice(0, 40)
const worker = (
  n: number,
  message: string,
  at: string,
  over: Partial<Deploy> = {},
  sha = SHAS[n as keyof typeof SHAS],
): Deploy => ({
  ...DEPLOY_BASE,
  id: `dep-${n}`,
  number: n,
  environment_id: DEV_DEPLOYS.id,
  commit: { sha: sha40(sha), message },
  type: 'push',
  pr: null,
  status: 'ready',
  outcome: 'ready',
  approved_by_worker: true,
  checked_ready: true,
  check_id: `chk-${n}`,
  created_at: at,
  finished_at: at,
  console_url: `${DEV_CONSOLE}/deployments/${n}`,
  stages: [],
  ...over,
})
/** What iii cloud lists for the same deployment (`GET /deployments`). */
const listed = (d: Deploy, by: string | null, over: Record<string, unknown> = {}) => ({
  id: d.id,
  number: d.number,
  environment_id: DEV_DEPLOYS.id,
  type: d.type,
  status: d.status,
  status_detail: null,
  current: false,
  commit: { sha: d.commit.sha, branch: 'dev', message: d.commit.message },
  stages: d.stages,
  error: null,
  rollback_of: null,
  replaced_by: d.replaced_by,
  triggered_by: { user_id: by, api_key_id: null },
  created_at: d.created_at,
  started_at: d.created_at,
  finished_at: d.finished_at,
  ...over,
})

const week = (): [Deploy, Deploy, Deploy, Deploy] => {
  const six = worker(6, 'Search: rank by stars', today(14, 34), { stages: passed(today(14, 34), [3, 130, 6, 44, 11]) })
  const five = worker(5, 'Drop the separate web container', today(2, 18), {
    stages: passed(today(2, 18), [3, 118, 5, 55, 11]),
  })
  const three = worker(3, 'Route through the http package', today(1, 58), {
    stages: passed(today(1, 58), [3, 104, 5, 47, 11]),
  })
  const two = {
    ...(devDeploys.find((d) => d.number === 2) as Deploy),
    id: 'dep-2',
    created_at: today(1, 47),
    finished_at: today(1, 47),
    stages: run(today(1, 47), [
      ['validation', 'passed', null, 3],
      ['build', 'passed', null, 110],
      ['resources', 'passed', null, 5],
      ['workers', 'failed', 'http · ROUTE_OUTSIDE_HTTP_GROUP', 28],
      ['routes_tls', 'pending', null, null],
    ]),
    commit: { sha: sha40(SHAS[2]), message: 'Your app starts its own web server' },
    check_id: null,
    approved_by_worker: false,
    checked_ready: false,
  }
  return [six, five, three, two]
}

const workersOf = (restarts: { search?: number } = {}) =>
  [
    ['api', 'http'],
    ['api', 'registry'],
    ['api', 'auth'],
    ['api', 'billing'],
    ['search', 'search'],
    ['search', 'indexer'],
    ['search', 'ranker'],
    ['jobs', 'queue'],
    ['jobs', 'cron'],
    ['jobs', 'mailer'],
    ['jobs', 'webhooks'],
  ].map(([group, w]) => ({
    group,
    worker: w,
    ready: true,
    restarts: w === 'search' ? (restarts.search ?? 0) : 0,
    crashloop: false,
  }))

const machines = {
  status: 'running',
  current_deployment_id: 'dep-6',
  engine: { status: 'ready', version: '0.27.0', restarted_at: null },
  groups: [
    ['api', ['http', 'registry', 'auth', 'billing'], 2, '1x'],
    ['search', ['search', 'indexer', 'ranker'], 1, '0.25x'],
    ['jobs', ['queue', 'cron', 'mailer', 'webhooks'], 1, '1x'],
  ].map(([name, current, n, size]) => ({
    name,
    workers: current,
    current_workers: current,
    size,
    effective_size: size,
    operation: null,
    replicas: { min: n, max: n, current: n },
    scale: null,
    fixed_reason: null,
    pending: false,
  })),
  limits: { groups: 3, replicas_per_group: 2, sizes: ['0.25x', '0.5x', '1x', '2x', '4x'], default_size: '1x' },
}

const preview = {
  target: { id: 'dep-5', number: 5, commit: SHAS[5] },
  returns: ['code', 'worker images', 'config version 4', 'which workers run in each group'],
  stays: ['data and secrets', 'resources added after #5', 'group sizes and replicas', "the environment's settings"],
  side_effects: ['Migrations run by #6 are not reverted.'],
  queue: '',
}

const brief = {
  handoff_id: 'ho-1',
  kind: 'ready',
  agent_problems: [1, 2].map((n) => ({ title: `p${n}`, file: null, line: null, detail: null, fix: null })),
  person_problems: [],
}
const checked = (id: string, handoff: string | null, at: string) => ({
  id,
  environment_id: DEV_DEPLOYS.id,
  commit: 'a',
  checked_at: at,
  duration_ms: 1,
  ready: true,
  problems: 0,
  handoff_id: handoff,
  manifest: null,
})
const nextStatus = (deploys: Deploy[]): Status => ({
  ...envPageStatus,
  project: {
    ...envPageStatus.project!,
    checkout: { branch: 'dev', head: sha40(SHAS[6]), changed_files: [], ahead: 0, not_served: [] },
  },
  check: null,
  checks: [
    checked('chk-6', 'ho-1', today(14, 30)),
    checked('chk-5', 'ho-0', today(2, 14)),
    checked('chk-3', null, today(1, 54)),
  ],
  handoff_brief: brief as never,
  deploys,
})

// Board 2 (and 3): #6 went live at 14:34 and search has restarted three times, at 14:36, 14:37 and 14:39.
const [six, five, three, two] = week()
const watchingList = {
  deployments: [listed(six, 'u1', { current: true }), listed(five, 'u1'), listed(three, 'u1'), listed(two, null)],
  next_cursor: null,
}
const watchingHealth = {
  status: 'degraded',
  checked_at: today(14, 39, 45),
  engine: 'ready',
  workers: workersOf({ search: 3 }),
  events: [
    ...[
      [14, 36],
      [14, 37],
      [14, 39],
    ].map(([h, m]) => ({
      at: today(h, m),
      type: 'restart',
      group: 'search',
      worker: 'search',
      detail: 'Out of memory',
    })),
    {
      at: today(14, 39),
      type: 'crashloop',
      group: 'search',
      worker: 'search',
      detail: 'Out of memory 3 times in 5 minutes.',
    },
  ],
}
const watchingCloud = {
  [apiPath('/deployments')]: { deployments: [], next_cursor: null },
  [apiPath('/deployments', DEV_DEPLOYS.id)]: watchingList,
  [apiPath('/health', DEV_DEPLOYS.id)]: watchingHealth,
  [apiPath('/machines', DEV_DEPLOYS.id)]: machines,
  [apiPath('/deployments/dep-5/rollback', DEV_DEPLOYS.id)]: preview,
}
const nextWatching: Board = {
  status: nextStatus([six, five, three, two]),
  context: { at: 'env', env: DEV_DEPLOYS.id },
  cloud: watchingCloud,
}
/** Board 3 is board 2 with "Roll back to #5" pressed. */
const nextRollback: Board = { ...nextWatching, dialog: true }

// Board 4: bruno's push deploys #8 at 16:10 (2 min 40 s so far); #7 is the rollback to #5 that serves since 14:41.
const seven = worker(7, 'Drop the separate web container', today(14, 41), {
  type: 'rollback',
  check_id: null,
  checked_ready: false,
  stages: run(today(14, 41), [
    ['validation', 'passed', null, 2],
    ['build', 'skipped', null, null],
    ['resources', 'passed', null, 1],
    ['config_secrets', 'passed', null, 3],
    ['workers', 'passed', '11 of 11 ready', 41],
    ['routes_tls', 'passed', null, 11],
  ]),
})
const eight = worker(8, 'Add slow-query stats', today(16, 10), {
  status: 'in_progress',
  outcome: 'running',
  finished_at: null,
  check_id: null,
  approved_by_worker: false,
  checked_ready: false,
  stages: [
    ...run(today(16, 10), [
      ['validation', 'passed', null, 3],
      ['build', 'passed', null, 121],
      ['resources', 'passed', null, 2],
      ['config_secrets', 'passed', null, 3],
    ]),
    {
      name: 'workers',
      status: 'in_progress',
      detail: '9 of 11 ready',
      started_at: today(16, 12, 9),
      finished_at: null,
    },
    { name: 'routes_tls', status: 'pending', detail: null, started_at: null, finished_at: null },
  ],
})
const elsewhereList = {
  deployments: [
    listed(eight, BRUNO, { status: 'in_progress' }),
    listed(seven, 'u1', { current: true, type: 'rollback', rollback_of: 'dep-5' }),
    listed(six, 'u1'),
    listed(five, 'u1'),
  ],
  next_cursor: null,
}
const nextElsewhere: Board = {
  status: nextStatus([eight, seven, six, five]),
  context: { at: 'env', env: DEV_DEPLOYS.id },
  cloud: {
    [apiPath('/deployments')]: { deployments: [], next_cursor: null },
    [apiPath('/deployments', DEV_DEPLOYS.id)]: elsewhereList,
    [apiPath('/health', DEV_DEPLOYS.id)]: {
      ...health,
      checked_at: today(16, 12, 30),
      workers: workersOf(),
      events: [],
    },
    [`/teams/${TEAM.id}/members`]: {
      members: [
        { user: { id: 'u1', email: 'you@example.com' }, role: 'developer', joined_at: today(1, 0) },
        { user: { id: BRUNO, email: 'bruno@example.com', name: 'bruno' }, role: 'developer', joined_at: today(1, 0) },
      ],
      invitations: [],
      roles: [],
      matrix: {},
    },
  },
}

// ---- Environment, redesigned (canvas Env5, Env6) ----
// Env5: dev serves; the strip adds its machines and its logs, the side its workers, data and address.
// Env6: production on main, which iii cloud's plan blocks; nothing serves it, its activity says what happened.

const hours7 = 7 * 3600
/** 24 buckets of 7 h ending now; `marks` puts [warn, error] on a bucket by index. */
const histogram = (marks: Record<number, [number, number]>) => ({
  step_seconds: hours7,
  buckets: Array.from({ length: 24 }, (_, i) => ({
    start: new Date(Date.now() - (24 - i) * hours7 * 1000).toISOString(),
    debug: 0,
    info: marks[i] ? 400 : 0,
    warn: marks[i]?.[0] ?? 0,
    error: marks[i]?.[1] ?? 0,
  })),
})
const envReads = (env: string) => ({
  [apiPath('/machines', env)]: machines,
  [apiPath('/logs/histogram', env)]: histogram({ 13: [40, 0], 15: [51, 1], 17: [136, 5] }),
  [apiPath('/resources', env)]: {
    resources: [
      { id: 'r-db', kind: 'database', alias: 'primary', status: 'ready', tier: 'shared', used_by: ['database'] },
      { id: 'r-state', kind: 'state', alias: 'default', status: 'ready', used_by: ['state'] },
    ],
  },
  [apiPath('/domains', env)]: { domains: [] },
  [apiPath('/variables', env)]: { variables: Array.from({ length: 22 }, (_, i) => ({ name: `VAR_${i}` })) },
})

const TEAMMATE = { id: 'u-sergio', name: 'Dana', type: 'user' }
const SYSTEM = { id: null, name: 'iii cloud', type: 'system' }
const ago = (min: number) => new Date(Date.now() - min * 60_000).toISOString()
export const blockedPlan = {
  can_deploy: false,
  fingerprint: 'f',
  plan: {
    deploy_issues: [],
    issues: [
      {
        code: 'MANIFEST_NOT_FOUND',
        kind: 'fix_in_repo',
        severity: 'block',
        location: { file: 'api/worker-compose-prod.lock' },
      },
      {
        code: 'INVALID_COMPOSE_FILE',
        kind: 'fix_in_repo',
        severity: 'block',
        location: { file: 'api/worker-compose-prod.yaml', line: 21, path: 'containers.http.worker' },
        context: {
          iii_code: 'MISSING_WORKER_DIRECTORY',
          message: "container 'http': worker directory api/workers/http does not exist",
        },
      },
      { code: 'LITERAL_CREDENTIAL', kind: 'fix_in_repo', severity: 'warn', location: { file: 'api/.env' } },
    ],
    source: {
      branch: 'main',
      commit: 'a9f74adebe9c8685cd3d87ae9e4192646f62a321',
      manifest: 'api/worker-compose-prod.yaml',
    },
  },
}
const envBlocked: Board = {
  status: { ...base, check: null, deploys: [] },
  context: { at: 'env', env: ENV.id },
  cloud: {
    [apiPath('/deployments')]: { deployments: [], next_cursor: null },
    [apiPath('/plan')]: blockedPlan,
    [apiPath('/resources')]: { resources: [] },
    [`/teams/${TEAM.id}/projects/p1/activity`]: {
      next_cursor: null,
      entries: [
        {
          id: 'a1',
          at: ago(60 * 24),
          type: 'deployment.expire',
          summary: 'Deployment #19 expired after 24 hours.',
          environment_id: ENV.id,
          actor: SYSTEM,
        },
        {
          id: 'a2',
          at: ago(60 * 48),
          type: 'deployment.need_action',
          summary: 'Deployment #19 needs your action.',
          environment_id: ENV.id,
          actor: SYSTEM,
        },
        {
          id: 'a3',
          at: ago(60 * 48 + 1),
          type: 'deployment.create',
          summary: 'Started deployment #19 of a9f74ad.',
          environment_id: ENV.id,
          actor: TEAMMATE,
        },
        {
          id: 'a4',
          at: ago(60 * 49),
          type: 'deployment.create',
          summary: 'Started deployment #17 of 98a3223.',
          environment_id: 'e-other',
          actor: { id: 'u1', name: 'you', type: 'user' },
        },
        {
          id: 'a5',
          at: ago(60 * 50),
          type: 'environment.update',
          summary: 'Changed settings of production.',
          environment_id: ENV.id,
          actor: { id: 'u1', name: 'you', type: 'user' },
        },
      ],
    },
  },
}

// ---- A deploy that failed, its retry, and promoting dev (canvas Env7, Env8, Env9) ----
// A later afternoon on registry: #20 failed at Build while dev serves #17 (Env7, Env8); a day on, dev serves #21 and
// production, on main, serves #22 (Env9). Commit times are fixed (the boards' own); who wrote them is you or Dana.

const DEV7 = { id: DEV_DEPLOYS.id, name: 'dev', production: false, branch: 'iii-cloud/ready-production' }
const ME = { id: 'u1', email: 'you@example.com', name: 'Ada Example' }
const at = (h: number, m: number, day = 28) => new Date(Date.UTC(2026, 10, day, h + 3, m)).toISOString()
const line = (sha: string, message: string, when: string, author = 'Ada Example') => ({
  sha: sha40(sha),
  message,
  author,
  committed_at: when,
})
const ahead7 = [
  line('2be71d0', 'Pin storage to the rust SDK 0.1.14', at(17, 58)),
  line('7c19f4a', 'Registry: list versions by publish date', at(17, 40)),
  line('41d8e2c', 'Index versions by worker and publish date', at(17, 22)),
  line('c5a0e19', 'Merge main into iii-cloud/ready-production', at(16, 5)),
  line('0b9f3d7', "Answer 404 for a worker that isn't published", at(15, 47)),
  line('3f6a1c2', 'Version the lock file', at(10, 3, 27)),
  line('8d2e9b4', 'Read the publish date from the manifest', at(9, 12, 27)),
]
const below = [
  line('6345b96', 'Uncommitted changes from main', at(17, 13, 26)),
  line('d738d2f', 'Drop cloud.web: the http package receives the traffic', at(2, 11, 26), 'Dana'),
]
/** Env7: dev's branch above #17's commit. */
const sinceSeventeen = {
  commits: [...ahead7, line('98a3223', 'Merge iii-cloud/ready-production into dev', at(14, 13, 26)), ...below],
}
/** Env9: the same seven above production's commit. */
const sinceProduction = {
  commits: [...ahead7, line('e3d145b', 'Merge pull request #41 into main', at(19, 10), 'Dana'), ...below],
}

const start = (h: number, m: number, day = 28) => at(h, m, day)
const dev = (n: number, sha: string, message: string, from: string, over: Partial<Deploy> = {}): Deploy =>
  worker(n, message, from, { check_id: null, approved_by_worker: false, checked_ready: false, ...over }, sha)
const failed20 = dev(20, '2be71d0', 'Pin storage to the rust SDK 0.1.14', start(17, 58), {
  status: 'failed',
  outcome: 'failed',
  finished_at: new Date(Date.parse(start(17, 58)) + 604_000).toISOString(),
  stages: [
    ...run(start(17, 58), [
      ['validation', 'passed', null, 3],
      ['build', 'failed', 'rust:1.91', 601],
    ]),
    ...['resources', 'config_secrets', 'workers', 'routes_tls'].map((name) => ({
      name,
      status: 'pending',
      detail: null,
      started_at: null,
      finished_at: null,
    })),
  ],
  error: { stage: 'build', worker: null, code: 'BUILD_TIMEOUT', hint: '', action: null },
  failure: {
    code: 'BUILD_TIMEOUT',
    stage: 'build',
    worker: null,
    title: 'pulling the base image rust:1.91 timed out',
    hint: null,
    log_tail: ['#4 [builder 1/6] FROM docker.io/library/rust:1.91', '#4 ERROR: context deadline exceeded'],
  },
})
const live17 = dev(17, '98a3223', 'Merge iii-cloud/ready-production into dev', start(14, 13, 27), {
  stages: passed(start(14, 13, 27), [3, 30, 5, 25, 10]),
  finished_at: new Date(Date.parse(start(14, 13, 27)) + 73_000).toISOString(),
})
const older = (n: number, sha: string, build: number, outcome: 'ready' | 'replaced') =>
  dev(n, sha, 'Merge iii-cloud/ready-production into dev', start(13 - (20 - n), 0, 27), {
    outcome,
    status: outcome === 'ready' ? 'ready' : 'replaced',
    stages: passed(start(13 - (20 - n), 0, 27), [3, build, 5, 50, 12]),
  })
const failedDeploys = [
  failed20,
  live17,
  older(16, '6345b96', 55, 'replaced'),
  older(15, '98a3223', 52, 'replaced'),
  older(14, '6345b96', 100, 'ready'),
  older(13, 'd738d2f', 120, 'ready'),
]
const failedList = {
  deployments: failedDeploys.map((d) =>
    listed(d, d.number === 20 ? null : 'u1', {
      current: d.number === 17,
      status: d.number === 17 ? 'ready' : d.status,
      commit: { sha: d.commit.sha, branch: 'iii-cloud/ready-production', message: d.commit.message },
    }),
  ),
  next_cursor: null,
}
const failedStatus: Status = {
  ...envPageStatus,
  connection: { ...envPageStatus.connection, user: ME },
  project: {
    ...envPageStatus.project!,
    environments: [{ ...ENV }, DEV7],
    environment: { ...DEV7, manifest: 'api/worker-compose.yaml', url: 'https://registry-2-dev.iii.cloud' },
    checkout: {
      branch: 'iii-cloud/ready-production',
      head: sha40('2be71d0'),
      changed_files: ['a.rs', 'b.rs', 'c.rs', 'd.rs'],
      ahead: 0,
      not_served: [],
    },
  },
  deploys: failedDeploys,
}
const failedCloud = {
  [apiPath('/deployments')]: { deployments: [], next_cursor: null },
  [apiPath('/deployments', DEV7.id)]: failedList,
  [apiPath('/commits', DEV7.id)]: sinceSeventeen,
  [apiPath('/config/versions', DEV7.id)]: {
    versions: [
      { number: 6, deployment_id: 'dep-20' },
      { number: 5, deployment_id: 'dep-17' },
    ],
  },
  [apiPath('/health', DEV7.id)]: { ...health, workers: workersOf() },
  ...envReads(DEV7.id),
}
const envFailed: Board = { status: failedStatus, context: { at: 'env', env: DEV7.id }, cloud: failedCloud }
/** Env8 is Env7 with "Retry #20" pressed. */
const envRetry: Board = { ...envFailed, dialog: true }

// Env9: production serves #22 (merged into main); dev has run #21 (2be71d0) for 16 hours.
const prod = (n: number, sha: string, over: Partial<Deploy>): Deploy => ({
  ...worker(
    n,
    'Merge pull request into main',
    ago(60 * (28 - n)),
    { type: 'merge', pr: n === 22 ? 41 : null, ...over },
    sha,
  ),
  environment_id: ENV.id,
  id: `dep-p${n}`,
  check_id: null,
})
const prod22 = prod(22, 'e3d145b', {
  created_at: ago(60 * 5),
  finished_at: ago(60 * 5),
  stages: passed(ago(60 * 5), [3, 40, 5, 30, 10]),
})
const prod19 = prod(19, 'a9f74ad', {
  status: 'canceled',
  outcome: 'canceled',
  created_at: ago(60 * 30),
  finished_at: ago(60 * 6),
  type: 'push',
})
const prod18 = prod(18, '9fbbe29', {
  status: 'replaced',
  outcome: 'replaced',
  created_at: ago(60 * 31),
  finished_at: ago(60 * 30),
  type: 'push',
})
const dev21 = dev(21, '2be71d0', 'Pin storage to the rust SDK 0.1.14', ago(60 * 16), {
  stages: passed(ago(60 * 16), [3, 30, 5, 25, 10]),
  finished_at: ago(60 * 16),
})
const promoteStatus: Status = {
  ...failedStatus,
  project: {
    ...failedStatus.project!,
    environment: { ...ENV, manifest: 'api/worker-compose.yaml', url: 'https://registry-2.iii.cloud' },
    checkout: { branch: 'main', head: sha40('e3d145b'), changed_files: [], ahead: 0, not_served: [] },
  },
  deploys: [prod22, prod19, prod18],
}
const asCloud = (d: Deploy, by: string, over: Record<string, unknown> = {}) =>
  listed(d, by, {
    environment_id: d.environment_id,
    commit: { sha: d.commit.sha, branch: 'main', message: d.commit.message },
    ...over,
  })
const envPromote: Board = {
  status: promoteStatus,
  context: { at: 'env', env: ENV.id },
  cloud: {
    [apiPath('/deployments')]: { deployments: [], next_cursor: null },
    [apiPath('/deployments', ENV.id)]: {
      deployments: [asCloud(prod22, 'u1', { current: true }), asCloud(prod19, 'u-dana'), asCloud(prod18, 'u-dana')],
      next_cursor: null,
    },
    [apiPath('/deployments', DEV7.id)]: {
      deployments: [asCloud(dev21, 'u1', { current: true, environment_id: DEV7.id })],
      next_cursor: null,
    },
    [apiPath('/commits', DEV7.id)]: sinceProduction,
    [apiPath('/health', DEV7.id)]: { ...health, workers: workersOf() },
    [apiPath('/logs/histogram', DEV7.id)]: histogram({ 21: [3, 0] }),
    [apiPath('/health', ENV.id)]: { ...health, workers: workersOf() },
    [apiPath('/logs/histogram', ENV.id)]: histogram({ 21: [3, 0] }),
    ...Object.fromEntries(Object.entries(envReads(ENV.id)).filter(([k]) => !k.includes('/logs/histogram'))),
    [`/teams/${TEAM.id}/members`]: {
      members: [
        {
          user: { id: 'u1', email: 'you@example.com', name: 'Ada Example' },
          role: 'developer',
          joined_at: today(1, 0),
        },
        { user: { id: 'u-dana', email: 'dana@example.com', name: 'Dana' }, role: 'developer', joined_at: today(1, 0) },
      ],
      invitations: [],
      roles: [],
      matrix: {},
    },
  },
}

/** The environment page with its workers in `sizes.length` machine groups, one of `sizes[i]` workers each. */
const groupsBoard = (sizes: number[]): Board => {
  const names = ['app', 'iii', 'jobs', 'search']
  const ws = sizes.flatMap((n, g) =>
    Array.from({ length: n }, (_, i) => ({
      group: names[g],
      worker: `${names[g]}-${String(i).padStart(2, '0')}`,
      ready: true,
      restarts: 0,
      crashloop: false,
    })),
  )
  const groups = sizes.map((_, g) => ({
    ...machines.groups[0],
    name: names[g],
    workers: [],
    current_workers: [],
    replicas: { min: 1, max: 1, current: 1 },
  }))
  return {
    ...envPage,
    cloud: {
      ...envPage.cloud,
      ...envReads(DEV_DEPLOYS.id),
      [apiPath('/machines', DEV_DEPLOYS.id)]: { ...machines, groups },
      [apiPath('/health', DEV_DEPLOYS.id)]: { ...health, workers: ws },
    },
  }
}

// Keyed by literal ids so `board('manage-overview')` type-checks.
export const boards = {
  'workers-1-group': groupsBoard([6]),
  'workers-2-groups': groupsBoard([3, 4]),
  'workers-4-groups': groupsBoard([4, 3, 5, 25]),
  'manage-overview': manageOverview,
  'env-page': { ...envPage, cloud: { ...envPage.cloud, ...envReads(DEV_DEPLOYS.id) } },
  'env-blocked': envBlocked,
  'next-watching': nextWatching,
  'next-rollback': nextRollback,
  'next-elsewhere': nextElsewhere,
  'env-failed': envFailed,
  'env-retry': envRetry,
  'env-promote': envPromote,
}
