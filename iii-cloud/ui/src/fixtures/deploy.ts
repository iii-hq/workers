// Deploy from this machine boards (U4): deploy-what, deploy-review, deploy-follow-*. A feature branch
// goes to `dev`, an environment on its own branch (it deploys by a push, no pull request).

import type { DeploymentEvent } from '../follow'
import type { CheckSummary, CloudDeployment, CommitLine, Deploy, Status } from '../types'
import { apiPath, type Board, base, DEPLOY_BASE, ENV, NOW, project, ready, request, run, st, T } from './base'

/** A full-length sha from its short form. */
const sha = (short: string) => short.padEnd(40, '0')
const line = (short: string, message: string): CommitLine => ({ sha: sha(short), message })

export const DEV = { id: '3f6b1c2d-8e9a-4b7c-9d0e-1f2a3b4c5d6e', name: 'dev', production: false, branch: 'dev' }
export const CHECKED = sha('9c04e7f')

const notServed = [
  line('a41c09e', 'Search: rank by stars'),
  line('7b2e5d1', 'Add trigram index for search'),
  line('c90f114', 'Billing worker for paid kits'),
]

export const devProject = (): NonNullable<Status['project']> => ({
  ...project(true),
  default_branch: 'main',
  checkout: {
    branch: 'feat/search-rank',
    head: notServed[0].sha,
    changed_files: ['api/src/search.ts', 'api/migrations/0008_trgm.sql', '.env'],
    ahead: 3,
    not_served: notServed,
  },
  environment: { ...DEV, manifest: 'api/worker-compose-prod.yaml', url: 'https://registry-2-dev.iii.cloud' },
  environments: [ENV, DEV],
  workspace: {
    mode: 'worktree',
    path: '~/workspaces/registry-iii-cloud-dev',
    branch: 'iii-cloud/ready-dev',
    // The folder's commit the agent's fixes come after.
    from_head: sha('4b8f001'),
    // The folder's HEAD when the worktree took it: nothing moved since.
    source_sha: notServed[0].sha,
  },
})

const composeFiles: Status['compose_files'] = [
  { path: 'api/worker-compose-prod.yaml', choosable: true, suggested_environment: null, issue: null, workers: 11 },
  {
    path: 'api/worker-compose.staging.yaml',
    choosable: true,
    suggested_environment: 'staging',
    issue: null,
    workers: 11,
  },
  { path: 'api/workers-compose.yaml', choosable: false, suggested_environment: null, issue: 'NOT_WORKER_COMPOSE' },
]

export const serving5: Deploy = {
  ...DEPLOY_BASE,
  id: 'dep-5',
  number: 5,
  environment_id: DEV.id,
  commit: { sha: sha('d738d2f'), message: 'Drop cloud.web' },
  type: 'push',
  status: 'ready',
  outcome: 'ready',
  pr: null,
  check_id: null,
  created_at: T(60 * 6 + 5),
  finished_at: T(60 * 6),
  console_url: 'https://cloud.iii.dev/iii/registry/dev/deployments/5',
}

/** The passed check: 6 commits dev doesn't have, 4 from the checkout and 2 by the agent. */
export const devCheck = {
  ...ready,
  id: 'chk-dev',
  environment_id: DEV.id,
  commit: CHECKED,
  base: serving5.commit.sha,
  checked_at: T(2),
  manifest: null,
  run: { ...run, check_id: 'chk-dev', commit: CHECKED },
  plan: {
    ...ready.plan,
    confirmations: { resources: [], overrides: [] },
    summary: { workers: 11, groups: ['app', 'jobs', 'web'] },
  },
  commits: [
    line('9c04e7f', 'Pin search to 0.4.2'),
    line('5e1d2a3', 'Add the billing lock'),
    line('4b8f001', 'Search: weight stars by recency'),
    ...notServed,
  ],
}

const summary = (id: string, min: number, ok: boolean): CheckSummary => ({
  id,
  environment_id: DEV.id,
  commit: CHECKED,
  checked_at: T(min),
  duration_ms: 2100,
  ready: ok,
  problems: ok ? 0 : 3,
  handoff_id: null,
  manifest: null,
})

/** Three checks since the last ready one (7 h ago): 11 min ago, 6 min ago, and the passing one 2 min ago. */
const checks = [
  summary('chk-dev', 2, true),
  summary('chk-2', 6, false),
  summary('chk-1', 11, false),
  summary('chk-0', 420, true),
]

const stripe = {
  ...request('STRIPE_SECRET_KEY', 'ask', 'set', 'Charges for paid kits', 8),
  environment_id: DEV.id,
  resolved_at: T(5),
}

const deploy6: Deploy = {
  ...DEPLOY_BASE,
  id: 'dep-6',
  number: 6,
  environment_id: DEV.id,
  commit: { sha: CHECKED, message: 'Pin search to 0.4.2' },
  pr: null,
  check_id: 'chk-dev',
  created_at: T(4),
  release_row: { status: 'passed', duration_ms: 6_000 },
  console_url: 'https://cloud.iii.dev/iii/registry/dev/deployments/6',
}
const head = [
  st('validation', 'passed', 'the plan matches the one you approved', 4_000),
  st('build', 'passed', 'app, jobs, web', 190_000),
  st('resources', 'passed', 'reused', 1_000),
  st('config_secrets', 'passed', null, 3_000),
]

export const running6: Deploy = {
  ...deploy6,
  stages: [
    ...head,
    { ...st('workers', 'in_progress', '8 of 11 ready', null), started_at: T(1) },
    st('routes_tls', 'pending', null, null),
  ],
}
export const live6: Deploy = {
  ...deploy6,
  status: 'ready',
  outcome: 'ready',
  finished_at: T(0),
  stages: [...head, st('workers', 'passed', '11 of 11 ready', 48_000), st('routes_tls', 'passed', null, 12_000)],
}
/* ── Next1, the deploy watched as it happens, at the board's default moment: t = 150 s ─────────────── */

/** The moment Next1 opens at, in seconds since #6 started. */
export const NEXT_T = 150
const START = NOW - NEXT_T * 1000
const at = (sec: number) => new Date(START + sec * 1000).toISOString()
const stage = (name: string, status: string, detail: string | null, from: number, to: number | null) => ({
  name,
  status,
  detail,
  started_at: at(from),
  finished_at: to == null ? null : at(to),
})

/** #6 at t = 150 s: Plan 3 s, Build 2 min 10 s, Database and secrets 6 s (a migration), Workers 11 s in, Address next. */
export const next6: Deploy = {
  ...deploy6,
  created_at: at(0),
  release_row: { status: 'passed', duration_ms: 3_000 },
  stages: [
    stage('validation', 'passed', '11 workers, 3 groups', 0, 3),
    stage('build', 'passed', 'dependencies from the cache', 3, 133),
    stage('resources', 'passed', '1 migration', 133, 134),
    stage('config_secrets', 'passed', null, 134, 136),
    { ...stage('workers', 'in_progress', null, 139, null) },
    { name: 'routes_tls', status: 'pending', detail: null, started_at: null, finished_at: null },
  ],
}

/** An earlier deployment in iii cloud's list: its six stages' lengths in seconds, one after the other. */
const listed = (
  number: number,
  status: CloudDeployment['status'],
  secs: number[],
  current = false,
): CloudDeployment => {
  const names = ['validation', 'build', 'resources', 'config_secrets', 'workers', 'routes_tls']
  let t = 0
  const from = NOW - (10 - number) * 3_600_000
  return {
    id: `dep-${number}`,
    number,
    environment_id: DEV.id,
    type: 'push',
    status,
    current,
    commit: { sha: sha('d738d2f') },
    triggered_by: { user_id: null, api_key_id: null },
    created_at: new Date(from).toISOString(),
    finished_at: new Date(from + secs.reduce((a, b) => a + b, 0) * 1000).toISOString(),
    stages: secs.map((s, i) => {
      const a = from + t * 1000
      t += s
      return {
        name: names[i],
        status: 'passed',
        detail: null,
        started_at: new Date(a).toISOString(),
        finished_at: new Date(from + t * 1000).toISOString(),
      }
    }),
  }
}
/** The last deploys: #5 took 3 min 12 s, #3 2 min 50 s, #1 3 min 20 s; #4 failed and #2 was replaced (neither went live). */
export const devDeployments: { deployments: CloudDeployment[] } = {
  deployments: [
    {
      ...listed(6, 'in_progress', []),
      created_at: next6.created_at,
      finished_at: null,
      commit: { sha: CHECKED },
      stages: next6.stages,
    },
    listed(5, 'ready', [3, 118, 2, 3, 55, 11], true),
    { ...listed(4, 'failed', [3, 20]), finished_at: null },
    listed(3, 'ready', [3, 104, 2, 3, 47, 11]),
    listed(2, 'replaced', [3, 100, 2, 3, 40, 11]),
    listed(1, 'ready', [3, 128, 3, 3, 52, 11]),
  ],
}

/** Worker -> the second it is up: 4 are at t = 150 s, 2 are on their way, 5 have not started. */
const WORKERS: [group: string, machines: number, workers: [name: string, upAt: number][]][] = [
  [
    'api',
    2,
    [
      ['http', 142],
      ['registry', 146],
      ['auth', 149],
      ['billing', 153],
    ],
  ],
  [
    'search',
    1,
    [
      ['search', 160],
      ['indexer', 166],
      ['ranker', 171],
    ],
  ],
  [
    'jobs',
    1,
    [
      ['queue', 144],
      ['cron', 151],
      ['mailer', 176],
      ['webhooks', 181],
    ],
  ],
]
const machines = {
  status: 'running',
  current_deployment_id: 'dep-5',
  engine: { status: 'ready', version: '0.27.0', restarted_at: null },
  groups: WORKERS.map(([name, n, w]) => ({
    name,
    workers: w.map(([x]) => x),
    replicas: { min: n, max: n, current: n },
  })),
}
/** A worker is listed once it exists: ready when up, not ready while it starts (`upAt - 8` s); the rest are not listed. */
const health = {
  status: 'degraded',
  checked_at: at(NEXT_T),
  engine: 'ready',
  workers: WORKERS.flatMap(([group, , w]) =>
    w
      .filter(([, upAt]) => NEXT_T >= upAt - 8)
      .map(([worker, upAt]) => ({ group, worker, ready: NEXT_T >= upAt, restarts: 0, crashloop: false })),
  ),
  events: [],
}
/** The board's log lines up to t = 150 s, newest first, as iii cloud's logs answer. */
const LOG: [sec: number, source: string, worker: string | null, message: string][] = [
  [3, 'build', null, '11 workers in 3 groups, nothing to create'],
  [8, 'build', null, 'building 3 images'],
  [41, 'build', null, 'dependency layer from the cache, 580 MB'],
  [129, 'build', null, 'pushed 3 images'],
  [137, 'release', null, 'applied 0008_trgm.sql'],
  [142, 'worker', 'http', 'listening on :3111'],
  [144, 'worker', 'queue', 'connected to the engine'],
  [146, 'worker', 'registry', 'registered 12 functions'],
  [149, 'worker', 'auth', 'registered 4 functions'],
]
const nextLogs = {
  lines: LOG.map(([sec, source, worker, message]) => ({
    time: at(sec),
    source,
    deployment_id: 'dep-6',
    group: null,
    worker,
    level: 'info',
    message,
    trace_id: null,
  })).reverse(),
  next_cursor: null,
}

/** The same lines as the deployment's own events, oldest first (what the stream replays). */
const logEvents = (lines: { time?: string; worker: string | null; message: string }[]): DeploymentEvent[] =>
  lines.map((l) => ({ type: 'log', at: l.time ?? at(0), log: { ...l } }))

export const failed6: Deploy = {
  ...deploy6,
  status: 'failed',
  outcome: 'failed',
  finished_at: T(1),
  stages: [...head, st('workers', 'failed', 'search · OOMKilled', 31_000), st('routes_tls', 'pending', null, null)],
  error: {
    stage: 'workers',
    worker: 'search',
    code: 'OOMKilled',
    hint: 'Machines in the jobs group on dev have 512 MB.',
    action: null,
  },
  failure: {
    code: 'OOMKilled',
    stage: 'workers',
    worker: 'search',
    title: 'The search worker ran out of memory while starting',
    hint: "Machines in the jobs group on dev have 512 MB, and search now loads the whole trigram index at start. Your machine has more memory, so the check here couldn't see it.",
    log_tail: [
      'search: loading trigram index (1.2M rows)',
      'search: heap 498 MB / 512 MB',
      'machine jobs-1 stopped: out of memory (exit 137)',
    ],
  },
}

const dev: Status = {
  ...base,
  project: devProject(),
  check: null,
  checks,
  compose_files: composeFiles,
  deploys: [serving5],
  secrets: [stripe],
}
const reviewed: Status = { ...dev, check: devCheck }
const follow = (d: Deploy) => ({ at: 'deploy' as const, env: DEV.id, deploy: d.id })

export const boards = {
  'deploy-what': { status: dev, context: { at: 'deploy', env: DEV.id } },
  // Check3: dev serves #5, and the last deploys' times come from iii cloud's list.
  'deploy-review': {
    status: reviewed,
    context: { at: 'deploy', env: DEV.id },
    cloud: { [apiPath('/deployments', DEV.id)]: devDeployments },
  },
  'deploy-follow-running': {
    status: { ...reviewed, deploys: [running6, serving5] },
    context: follow(running6),
    stream: {
      deployment: logEvents([
        { worker: null, message: 'applying migration 0008_trgm.sql · done' },
        { worker: 'billing', message: 'started in group app' },
        { worker: 'search', message: 'loading trigram index (1.2M rows)' },
      ]),
    },
  },
  'deploy-follow-live': {
    status: { ...reviewed, deploys: [live6, serving5] },
    context: follow(live6),
    cloud: {
      [apiPath('/machines', DEV.id)]: {
        ...machines,
        groups: [
          {
            name: 'app',
            workers: Array.from({ length: 11 }, (_, i) => `w${i}`),
            replicas: { min: 2, max: 2, current: 2 },
          },
        ],
      },
      [apiPath('/health', DEV.id)]: {
        status: 'healthy',
        checked_at: T(0),
        engine: 'ready',
        workers: Array.from({ length: 11 }, (_, i) => ({
          group: 'app',
          worker: `w${i}`,
          ready: true,
          restarts: 0,
          crashloop: false,
        })),
        events: [],
      },
    },
  },
  // Next1 at t = 150 s: what the screen reads (the list with its stages, the machine groups, the health, the logs).
  'next-deploying': {
    status: { ...reviewed, deploys: [next6, serving5] },
    context: follow(next6),
    cloud: {
      [apiPath('/deployments', DEV.id)]: devDeployments,
      [apiPath('/machines', DEV.id)]: machines,
      [apiPath('/health', DEV.id)]: health,
    },
    stream: { deployment: logEvents([...nextLogs.lines].reverse()) },
  },
  'deploy-follow-failed': { status: { ...reviewed, deploys: [failed6, serving5] }, context: follow(failed6) },
} satisfies Record<string, Board>
