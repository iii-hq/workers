// The Logs boards (canvas Logs1, Logs2 and Phone-Logs): registry's dev, which serves #17 since 27 Nov 07:55 in the
// person's time (UTC−3), read on 29 Nov at 00:20. Times are absolute, so a capture pins the clock to `LOGS_NOW` and
// the zone to America/Sao_Paulo.

import type { Deploy, Health, LogHistogram, Status } from '../types'
import { apiPath, type Board, base, DEPLOY_BASE, st } from './base'
import { DEV, devList, devProject } from './deploys'

const DEV_CONSOLE = 'https://cloud.iii.dev/iii/registry/dev'

export const LOGS_NOW = Date.parse('2026-11-29T03:20:00Z')
export const TRACE = '4f1c9a2e7b3d4a6c9e1f0b8d5a2c7e31'

const dep = (n: number, sha: string, live: string): Deploy => ({
  ...DEPLOY_BASE,
  id: `dep-${n}`,
  number: n,
  environment_id: DEV.id,
  commit: { sha, message: 'Search: rank by stars' },
  type: 'push',
  pr: null,
  status: 'ready',
  outcome: 'ready',
  stages: [st('validation', 'passed', null, 5_000)],
  created_at: new Date(Date.parse(live) - 200_000).toISOString(),
  finished_at: live,
  console_url: `${DEV_CONSOLE}/deployments/${n}`,
})
const d17 = dep(17, '98a3223f1b2c3d4e5f60718293a4b5c6d7e8f901', '2026-11-27T10:55:00Z')
const d16 = {
  ...dep(16, '5be1d09a2b3c4d5e6f708192a3b4c5d6e7f80912', '2026-11-27T09:50:00Z'),
  status: 'replaced',
  outcome: 'replaced',
} as Deploy

const logsStatus: Status = {
  ...base,
  project: devProject,
  check: null,
  deploys: [d17, d16],
  refreshed_at: new Date(LOGS_NOW).toISOString(),
}

const list = {
  ...devList,
  deployments: [
    {
      ...devList.deployments[0],
      id: d17.id,
      number: 17,
      current: true,
      commit: { ...devList.deployments[0].commit, sha: d17.commit.sha },
      status: 'ready',
      finished_at: d17.finished_at,
      created_at: d17.created_at,
    },
    {
      ...devList.deployments[1],
      id: d16.id,
      number: 16,
      current: false,
      commit: { ...devList.deployments[1].commit, sha: d16.commit.sha },
      status: 'replaced',
      finished_at: d16.finished_at,
      created_at: d16.created_at,
    },
  ],
}

const health: Health & { engine: string } = {
  status: 'healthy',
  checked_at: new Date(LOGS_NOW).toISOString(),
  engine: 'ready',
  workers: ['http', 'database', 'secrets', 'storage', 'registry'].map((worker) => ({
    group: 'app',
    worker,
    ready: true,
    restarts: 0,
    crashloop: false,
  })),
  events: [{ at: '2026-11-27T10:56:49Z', type: 'engine_restart', detail: 'The engine restarted' }],
}

const line = (
  time: string,
  level: string,
  worker: string | null,
  message: string,
  extra: Record<string, unknown> = {},
) => ({
  time,
  source: worker === 'build' ? 'build' : worker === 'engine' ? 'engine' : 'worker',
  deployment_id: 'dep-17',
  group: worker === 'build' || worker === 'engine' ? null : 'app',
  worker,
  level,
  message,
  trace_id: null,
  span_id: null,
  ...extra,
})
const refused = 'engine WebSocket connect failed: Connection refused (os error 111)'

const L = {
  read: line('2026-11-27T10:59:30Z', 'warn', 'engine', 'Worker WebSocket read failed'),
  frames: line(
    '2026-11-27T10:59:03Z',
    'warn',
    'engine',
    'dropping `registertrigger` frames from worker storage (rust SDK 0.1.14-rc.3): this engine has no such message; run compose::update worker=storage',
  ),
  observe: line(
    '2026-11-27T10:59:00Z',
    'warn',
    'database',
    'observe: `ade::ui::asset` is not registered yet: its args and filter paths are checked when it registers',
  ),
  slow: line('2026-11-27T10:58:12Z', 'warn', 'http', 'GET /v1/workers/storage took 2.41 s', {
    trace_id: TRACE,
    span_id: 'a1b2c3d4e5f60718',
  }),
  secrets: line(
    '2026-11-27T10:56:51.643Z',
    'error',
    'secrets',
    `2026-11-27T10:56:51.643576Z ERROR iii_helpers::observability: ${refused}`,
  ),
  http: line('2026-11-27T10:56:50Z', 'error', 'http', refused),
  db16: line('2026-11-27T09:58:29Z', 'error', 'database', refused, { deployment_id: 'dep-16' }),
  cacheRegistry: line(
    '2026-11-27T09:58:05Z',
    'error',
    'build',
    'importing cache from registry: cache-registry: not found',
    { deployment_id: 'dep-16' },
  ),
  cacheStorage: line(
    '2026-11-27T09:55:59Z',
    'error',
    'build',
    'importing cache from registry: cache-storage: not found',
    { deployment_id: 'dep-16' },
  ),
  cacheHttp: line('2026-11-27T09:55:40Z', 'error', 'build', 'importing cache from registry: cache-http: not found', {
    deployment_id: 'dep-16',
  }),
}

/** Warnings and errors per hour, 26 Nov 01:00 to now: three bursts, the biggest on 27 Nov 07:00 (#16 and #17). [lines, of them errors]. */
const SHAPE: [number, number][] = [
  [5, 0],
  [4, 0],
  [3, 0],
  ...Array<[number, number]>(7).fill([0, 0]),
  [3, 0],
  [5, 0],
  [23, 2],
  [9, 0],
  [6, 0],
  [4, 0],
  [3, 0],
  ...Array<[number, number]>(7).fill([0, 0]),
  [3, 0],
  [3, 0],
  [4, 0],
  [6, 0],
  [11, 0],
  [41, 2],
  [71, 2],
  ...Array<[number, number]>(42).fill([0, 0]),
]
const START = Date.parse('2026-11-26T04:00:00Z')
const histogram: LogHistogram = {
  step_seconds: 3600,
  buckets: SHAPE.map(([n, error], i) => ({
    start: new Date(START + i * 3_600_000).toISOString(),
    error,
    warn: n - error,
    info: 0,
  })),
}

const page = (lines: object[], next_cursor: string | null = 'c1') => ({ lines, next_cursor })

/** What `/logs/facets` counts over the 7 days: 6 errors and 198 warnings, as the histogram's buckets add up. */
const facets = {
  total: 4_212,
  levels: [
    { value: 'error', count: 6 },
    { value: 'warn', count: 198 },
    { value: 'info', count: 4_008 },
    { value: 'debug', count: 0 },
  ],
  sources: [
    { value: 'worker', count: 3_900 },
    { value: 'engine', count: 312 },
  ],
  workers: {
    values: [
      { value: 'http', count: 2_410, errors: 1, last_error: null },
      { value: 'secrets', count: 640, errors: 1, last_error: null },
    ],
    other: { values: 0, count: 0 },
  },
  deployments: {
    values: [
      { value: 'dep-17', count: 3_100 },
      { value: 'dep-16', count: 1_112 },
    ],
    other: { values: 0, count: 0 },
  },
}

const logsCloud = (lines: object[], hist: LogHistogram | null, next: string | null = 'c1') => ({
  [apiPath('/logs/facets', DEV.id)]: facets,
  [apiPath('/deployments', DEV.id)]: list,
  [apiPath('/health', DEV.id)]: health,
  [apiPath('/logs', DEV.id)]: page(lines, next),
  ...(hist ? { [apiPath('/logs/histogram', DEV.id)]: hist } : {}),
})

/** Logs1: warnings and errors, the whole 3 days (the first 10 of 204 lines); the first read is #17's engine restart line. */
const lines1 = [
  L.read,
  L.frames,
  L.observe,
  L.slow,
  L.secrets,
  L.http,
  L.db16,
  L.cacheRegistry,
  L.cacheStorage,
  L.cacheHttp,
]

/** Logs2: one trace, 8 lines, newest first as `/logs` answers. */
const traceLines = [
  line('2026-11-27T10:58:12.182Z', 'info', 'http', '← 200 in 2.41 s, 1.2 kB', { trace_id: TRACE }),
  line('2026-11-27T10:58:12.181Z', 'warn', 'http', 'GET /v1/workers/storage took 2.41 s', { trace_id: TRACE }),
  line('2026-11-27T10:58:11.829Z', 'info', 'registry', 'storage 0.4.2: download URL signed, valid 15 min', {
    trace_id: TRACE,
  }),
  line('2026-11-27T10:58:11.761Z', 'info', 'state', 'get workers/storage: not cached', { trace_id: TRACE }),
  line('2026-11-27T10:58:11.751Z', 'warn', 'database', 'slow query: 1.94 s (over 1 s); seq scan on versions', {
    trace_id: TRACE,
  }),
  line(
    '2026-11-27T10:58:09.811Z',
    'info',
    'database',
    "select * from versions where worker = 'storage' order by published_at desc",
    { trace_id: TRACE },
  ),
  line('2026-11-27T10:58:09.783Z', 'info', 'registry', 'resolve storage (latest)', { trace_id: TRACE }),
  line('2026-11-27T10:58:09.771Z', 'info', 'http', '→ GET /v1/workers/storage', { trace_id: TRACE }),
]

/** Phone-Logs: since #17 went live; what iii cloud pushes once Follow is on (a gap, then two lines). */
const phoneHist: LogHistogram = {
  step_seconds: 7200,
  buckets: Array.from({ length: 22 }, (_, i) => ({
    start: new Date(Date.parse('2026-11-27T10:55:00Z') + i * 7_200_000).toISOString(),
    error: i === 0 ? 2 : 0,
    warn: i === 0 ? 64 : 0,
    info: 0,
  })),
}

export const boards = {
  'env-logs': {
    status: logsStatus,
    context: { at: 'logs', env: DEV.id, level: 'warn' },
    cloud: logsCloud(lines1, histogram),
  },
  'env-logs-trace': {
    status: logsStatus,
    context: { at: 'logs', env: DEV.id, trace: TRACE },
    cloud: logsCloud(traceLines, null, null),
  },
  'env-logs-phone': {
    status: logsStatus,
    context: { at: 'logs', env: DEV.id, level: 'warn', period: 'live' },
    cloud: logsCloud([L.slow, L.secrets, L.http], phoneHist, null),
    stream: {
      logs: [
        { type: 'gap', missed: 12 },
        { type: 'line', line: L.frames },
        { type: 'line', line: L.read },
      ],
    },
  },
} satisfies Record<string, Board>
