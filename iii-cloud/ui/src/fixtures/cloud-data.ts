// What the cloud answers to the data layer's reads (`cloudData.ts`), by full GET path without a query (a board's
// `cloud` answers every query of a path). Values are release-control's production (the live shapes of 14 Dec),
// registry's dev and activity-report's production. Spread `cloudData()` into a board's `cloud`; `held` is a plan that
// waits for a person (`needs_action`) and `heldCommit` the commit it plans.

import type {
  ConfigDiff,
  ConfigVersionList,
  ConfigView,
  DeploymentStats,
  DomainList,
  EnvHealth,
  EnvMachines,
  EnvTraffic,
  LogFacets,
  MachineUsage,
  PlanReview,
  ProjectsSummary,
  ResourceList,
  ScaleEvents,
  TrafficSeries,
} from '../types'
import { apiPath, ENV, NOW, T, TEAM } from './base'

const HOUR = 3_600_000
const iso = (ms: number) => new Date(ms).toISOString()
const bars = (n: number, f: (i: number) => number) => Array.from({ length: n }, (_, i) => f(i))
const series = (n: number, requests: (i: number) => number, errors: (i: number) => number = () => 0): TrafficSeries => {
  const r = bars(n, requests)
  const e = bars(n, errors)
  const timed = r.reduce((a, b) => a + b, 0)
  return {
    requests: r,
    errors: e,
    timed,
    under_100ms: Math.round(timed * 0.88),
    under_300ms: Math.round(timed * 0.97),
    under_1200ms: Math.round(timed * 0.995),
    under_5s: timed,
  }
}
const wave = (i: number) => 40 + ((i * 37) % 90)

export const heldCommit = '9fceb02d0ae598e95dc970b74767f19372d61af8'
const zero = { queued: 0, in_progress: 0, needs_action: 0, ready: 0, failed: 0, replaced: 0, canceled: 0 }
const deployment = (number: number, status: 'ready' | 'failed' | 'needs_action', current: boolean) => ({
  id: `dep-rc-${number}`,
  number,
  environment_id: ENV.id,
  type: 'push',
  status,
  current,
  commit: { sha: heldCommit, branch: 'main', message: `Deploy ${number}` },
  triggered_by: { user_id: 'u1', api_key_id: null },
  created_at: T(90),
  started_at: T(89),
  finished_at: status === 'needs_action' ? null : T(86),
})

export const summary: ProjectsSummary = {
  period: '24h',
  step_seconds: 3600,
  since: iso(NOW - 24 * HOUR),
  as_of: T(2),
  team: {
    traffic: series(24, wave, (i) => (i === 20 ? 3 : 0)),
    environments: { total: 4, live: 3, not_live: 0, stopped: 1, paused_idle: 0 },
    deployments: { since: iso(NOW - 8 * HOUR), total: 3, ...zero, ready: 1, failed: 1, needs_action: 1 },
  },
  projects: [
    {
      id: 'p-rc',
      name: 'release-control',
      endpoint_slug: 'release-control',
      repository: { id: 1_071_338_220, full_name: 'iii-hq/release-control', default_branch: 'main' },
      created_at: '2026-12-04T13:44:52Z',
      needs: 2,
      traffic: series(24, wave, (i) => (i === 20 ? 3 : 0)),
      environments: [
        {
          id: ENV.id,
          name: 'production',
          production: true,
          branch: 'main',
          deploy_trigger: 'push',
          status: 'active',
          url: 'https://release-control.iii.cloud',
          start_failure: null,
          stopped_for: null,
          health: { status: 'degraded', checked_at: T(1), crashlooping: ['queue'] },
          current: deployment(21, 'ready', true),
          latest: deployment(22, 'needs_action', false),
          waiting: 1,
          needs: [
            { kind: 'deployment_waits', count: 1 },
            { kind: 'crash_loop', count: 1 },
          ],
          traffic: series(24, wave, (i) => (i === 20 ? 3 : 0)),
        },
        {
          id: 'e-rc-test',
          name: 'test',
          production: false,
          branch: 'develop',
          deploy_trigger: 'push',
          status: 'stopped',
          url: null,
          start_failure: null,
          stopped_for: null,
          health: { status: 'stopped', checked_at: T(1), crashlooping: [] },
          current: null,
          latest: null,
          waiting: 0,
          needs: [],
          traffic: series(24, () => 0),
        },
      ],
    },
  ],
}

export const traffic: EnvTraffic = {
  period: '24h',
  step_seconds: 900,
  since: iso(NOW - 24 * HOUR),
  as_of: T(2),
  buckets: bars(96, (i) => i).map((i) => {
    const s = series(
      1,
      () => wave(i),
      () => (i === 80 ? 2 : 0),
    )
    return {
      start: iso(NOW - (96 - i) * 900_000),
      requests: s.requests[0],
      errors: s.errors[0],
      timed: s.timed,
      under_100ms: s.under_100ms,
      under_300ms: s.under_300ms,
      under_1200ms: s.under_1200ms,
      under_5s: s.under_5s,
    }
  }),
}

export const health: EnvHealth = {
  status: 'degraded',
  checked_at: T(1),
  engine: 'ready',
  workers: [
    { group: 'app', worker: 'worker-release-control', ready: true, restarts: 0, crashloop: false },
    { group: 'app', worker: 'queue', ready: false, restarts: 6, crashloop: true },
    { group: 'iii', worker: 'http', ready: true, restarts: 0, crashloop: false },
  ],
  events: [
    { at: T(14), type: 'crashloop', group: 'app', worker: 'queue', detail: 'queue restarted 6 times in 10 minutes.' },
    { at: T(2900), type: 'scale', group: 'iii-cron', detail: 'From 1 to 0 replicas: replicas changed.' },
  ],
}

export const machines: EnvMachines = {
  groups_version: 'f27333a5e937016c',
  status: 'running',
  current_deployment_id: 'dep-rc-21',
  engine: { status: 'ready', version: '0.27.1', restarted_at: null },
  groups: [
    {
      name: 'app',
      workers: ['worker-release-control', 'queue'],
      current_workers: ['worker-release-control', 'queue'],
      size: '0.5x',
      effective_size: '0.5x',
      operation: { generation: 'a7f0bbf93ef3', state: 'ready', requested_size: '0.5x', applied_size: '0.5x' },
      waiting_for_machine: false,
      replicas: { current: 1 },
      fixed_reason: null,
      pending: false,
    },
    {
      name: 'iii',
      workers: ['http'],
      current_workers: ['http'],
      size: '1x',
      effective_size: '1x',
      operation: null,
      replicas: { current: 1 },
      fixed_reason: null,
      platform: true,
      pending: false,
    },
  ],
  limits: { groups: 3, sizes: ['0.25x', '0.5x', '1x', '2x', '4x'], default_size: '1x' },
}

export const usage: MachineUsage = {
  step_seconds: 300,
  since: iso(NOW - 2 * 24 * HOUR),
  groups: [
    {
      name: 'app',
      points: bars(12, (i) => i).map((i) => ({
        at: iso(NOW - (12 - i) * 300_000),
        cpu_millicores: 90 + ((i * 29) % 60),
        replica_cpu_millicores: 70 + ((i * 17) % 50),
        replica_memory_bytes: 325_058_560 + i * 1_048_576,
        replicas: 1,
      })),
    },
  ],
}

export const scaleEvents: ScaleEvents = {
  events: [{ at: T(2900), group: 'iii-cron', from: 1, to: 0, reason: 'replicas changed' }],
  next_cursor: null,
}

const day = (date: string, ready: number, failed: number) => ({
  date,
  counts: { ...zero, ready, failed },
  duration: ready ? { count: ready, median_seconds: 107, p90_seconds: 160 } : null,
  recovery: failed ? { count: failed, median_seconds: 900, p90_seconds: 900 } : null,
})
export const deploymentStats: DeploymentStats = {
  period: '7d',
  utc_offset: -180,
  since: '2026-12-08T03:00:00Z',
  counts: { ...zero, ready: 13, replaced: 1, failed: 1, needs_action: 1 },
  days: [day('2026-12-08', 2, 0), day('2026-12-09', 1, 1), day('2026-12-10', 3, 0), day('2026-12-11', 2, 0)],
  summary: {
    counts: { ...zero, ready: 8, failed: 1 },
    failed_at: { validation: 0, build: 1, resources: 0, config_secrets: 0, workers: 0, routes_tls: 0 },
    duration: { count: 8, median_seconds: 107, p90_seconds: 160 },
    recovery: { count: 1, median_seconds: 900, p90_seconds: 900 },
    last_failure: { number: 18, fixed_by: 19, recovery_seconds: 900 },
  },
}

export const logFacets: LogFacets = {
  total: 171_946,
  levels: [
    { value: 'error', count: 33 },
    { value: 'warn', count: 410 },
    { value: 'info', count: 171_503 },
    { value: 'debug', count: 0 },
  ],
  sources: [
    { value: 'worker', count: 162_651 },
    { value: 'engine', count: 9_295 },
  ],
  workers: {
    values: [
      {
        value: 'http',
        count: 111_397,
        errors: 32,
        last_error: { time: T(20), message: 'Worker WebSocket read failed' },
      },
      { value: 'queue', count: 52_240, errors: 1, last_error: { time: T(14), message: 'AMQP connection reset' } },
    ],
    other: { values: 0, count: 0 },
  },
  deployments: {
    values: [
      { value: 'dep-rc-21', count: 33_518 },
      { value: 'dep-rc-20', count: 21_004 },
    ],
    other: { values: 0, count: 0 },
  },
}

export const config: ConfigView = {
  version: 12,
  draft_changed: true,
  source_commit: heldCommit,
  workers: [
    {
      name: 'http',
      origin: 'registry',
      role: 'http',
      fields: [
        {
          key: 'cors.allowed_origins',
          value: ['https://release-control.iii.cloud'],
          draft: ['https://release-control.iii.cloud', 'https://release.iii.dev'],
          source: 'ui',
          editable: true,
          applies: 'live',
        },
        { key: 'port', value: 3111, draft: 3111, source: 'managed', editable: false, applies: 'restart:app' },
      ],
    },
    {
      name: 'queue',
      origin: 'registry',
      role: 'resource',
      fields: [
        {
          key: 'adapter.config.max_attempts',
          value: 3,
          draft: 3,
          source: 'default',
          editable: true,
          applies: 'restart:app',
        },
      ],
    },
  ],
}

export const configVersions: ConfigVersionList = {
  versions: [
    {
      number: 12,
      status: 'good',
      deployment_id: 'dep-rc-21',
      applied_by: 'u1',
      applied_at: '2026-12-12T13:57:42Z',
      restarts: ['app'],
    },
    {
      number: 11,
      status: 'failed',
      deployment_id: 'dep-rc-20',
      applied_by: 'u2',
      applied_at: '2026-12-11T10:00:00Z',
      restarts: ['app'],
    },
    {
      number: 1,
      status: 'good',
      deployment_id: 'dep-rc-1',
      applied_by: 'u1',
      applied_at: '2026-12-04T13:56:43Z',
      restarts: ['iii'],
    },
  ],
}

export const configDiff: ConfigDiff = {
  from: 11,
  to: 12,
  changes: [{ worker: 'queue', key: 'adapter.config.max_attempts', before: 3, after: 5 }],
}

export const domains: DomainList = {
  domains: [
    {
      id: 'dom-active',
      hostname: 'release.iii.dev',
      status: 'active',
      verification: {
        type: 'TXT',
        name: '_iii-cloud.release.iii.dev',
        value: 'iii-verify=4921f8ace9ab44bcbf4eac3ca7b6',
      },
      created_at: '2026-12-04T14:06:42Z',
    },
    {
      id: 'dom-pending',
      hostname: 'releases.iii.dev',
      status: 'pending_dns',
      verification: { type: 'TXT', name: '_iii-cloud.releases.iii.dev', value: 'iii-verify=7f3a9c1e' },
      created_at: '2026-12-13T09:00:00Z',
    },
  ],
}

export const resources: ResourceList = {
  resources: [
    {
      id: 'res-queue',
      kind: 'queue',
      alias: 'default',
      mode: 'managed',
      status: 'ready',
      used_by: ['queue'],
      size: null,
      backup_retention_days: null,
      cors_origins: null,
      connection: [],
      credentials: null,
      snapshot: null,
      delete_after: null,
      created_at: '2026-12-04T13:59:43Z',
      reading: {
        read_at: T(2),
        bytes: 0,
        connections: null,
        busiest_login: null,
        messages_ready: 0,
        messages_unacknowledged: 0,
        objects: null,
      },
    },
    {
      id: 'res-db',
      kind: 'database',
      alias: 'primary',
      mode: 'managed',
      status: 'ready',
      used_by: ['database'],
      size: 'small',
      tier: 'shared',
      backup_retention_days: 7,
      cors_origins: null,
      connection: [{ name: 'DATABASE_PRIMARY_URL', status: 'set', source: 'manifest' }],
      credentials: { rotated_at: '2026-12-10T08:00:00Z', rotating: false },
      credential_options: [
        { id: 'cred-owner', preset: 'owner', status: 'ready', schema: null },
        { id: 'cred-audit', preset: 'owner', status: 'ready', schema: 'audit' },
      ],
      rotation: null,
      snapshot: { last_at: T(600) },
      delete_after: null,
      created_at: '2026-12-04T13:59:40Z',
      reading: {
        read_at: T(2),
        bytes: 48_234_496,
        connections: 7,
        busiest_login: { connections: 5, limit: 25 },
        messages_ready: null,
        messages_unacknowledged: null,
        objects: null,
        schemas: [
          { name: 'audit', bytes: 1_048_576 },
          { name: 'public', bytes: 41_943_040 },
        ],
      },
    },
  ],
}

/** The plan of the held deployment: it creates a database and the console's compose file replaces a setting. */
export const held: PlanReview = {
  can_deploy: true,
  fingerprint: 'b6a945e4699fa37072c00c042aa7df78a301ba8c5d1e9f2a3b4c5d6e7f8091a2',
  plan: {
    environment: 'production',
    source: { commit: heldCommit, branch: 'main', manifest: 'worker-compose-cloud.yaml' },
    overrides: [
      {
        setting: 'healthcheck',
        console: { path: '/ready', timeout: '10s' },
        file: { path: '/health', timeout: '30s' },
      },
    ],
    settings: { healthcheck: { path: '/health', timeout: '30s', source: 'file' } },
    workers: [{ name: 'worker-release-control', kind: 'path', runtime: 'node@24', runtime_source: 'file' }],
    groups: [
      {
        name: 'app',
        workers: ['worker-release-control'],
        size: '0.5x',
        fixed_reason: null,
        source: { workers: 'file', size: 'ui' },
      },
    ],
    resources: [
      {
        kind: 'database',
        alias: 'analytics',
        mode: 'managed',
        action: 'create',
        via: 'database',
        binding: 'DATABASE_ANALYTICS_URL',
        postgres: { database: 'new', tier: 'shared', placement: 'database' },
      },
      { kind: 'queue', alias: 'default', mode: 'managed', action: 'reuse', via: 'queue', binding: 'QUEUE_URL' },
    ],
    variables: [
      {
        name: 'APP_BASE_URL',
        type: 'variable',
        required_by: ['worker-release-control'],
        applies: 'after_restart:app',
        status: 'set',
      },
    ],
    issues: [
      { code: 'QUEUE_SEMANTICS_CHANGED', severity: 'warn', location: { file: 'worker-compose-cloud.yaml', line: 14 } },
    ],
    deploy_issues: [],
  },
}

/** Every read above, by the full path a board's `cloud` is keyed with. */
export function cloudData(envId: string = ENV.id): Record<string, unknown> {
  const at = (path: string) => apiPath(path, envId)
  return {
    [`/teams/${TEAM.id}/projects/summary`]: summary,
    [at('/traffic')]: traffic,
    [at('/health')]: health,
    [at('/machines')]: machines,
    [at('/machines/usage')]: usage,
    [at('/machines/scale-events')]: scaleEvents,
    [at('/deployments/stats')]: deploymentStats,
    [at('/logs/facets')]: logFacets,
    [at('/config')]: config,
    [at('/config/versions')]: configVersions,
    [at('/config/versions/12/diff')]: configDiff,
    [at('/domains')]: domains,
    [at('/resources')]: resources,
    [at('/plan')]: held,
  }
}
