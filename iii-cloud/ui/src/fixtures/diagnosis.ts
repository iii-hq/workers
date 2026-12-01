// Next5: a failed deployment with iii cloud's diagnosis. bruno's push #8 failed at Workers (search needs REDIS_URL, dev
// has no such variable) while #7 still serves; the stage times, the log line and the 14 names are the canvas's.

import type { Deploy, DiagnosisView, Status } from '../types'
import { apiPath, type Board, base, DEPLOY_BASE, TEAM } from './base'
import { DEV, devProject } from './deploys'

/** Today at `h:m:s` local, as the canvas's times read. */
const at = (h: number, m: number, s = 0) => {
  const d = new Date()
  d.setHours(h, m, s, 0)
  return d
}
const stage = (name: string, status: string, detail: string | null, from: Date, ms: number | null) => ({
  name,
  status,
  detail,
  started_at: ms == null ? null : from.toISOString(),
  finished_at: ms == null ? null : new Date(from.getTime() + ms).toISOString(),
})

const SHA = '5d0e3aa7c1b2d3e4f5a6b7c8d9e0f1a2b3c4d5e6'
const CONSOLE = 'https://cloud.iii.dev/iii/registry/dev/deployments'

// #8: 3 s, 2 min 1 s, 5 s, then Workers stopped after 1 min 5 s (10 of 11 up); the address was not run.
const t0 = at(16, 10)
const at8 = (s: number) => new Date(t0.getTime() + s * 1000)
const dep8: Deploy = {
  ...DEPLOY_BASE,
  id: 'dep-8',
  number: 8,
  environment_id: DEV.id,
  commit: { sha: SHA, message: 'Search: cache results in Redis' },
  type: 'push',
  pr: null,
  status: 'failed',
  outcome: 'failed',
  approved_by_worker: false,
  checked_ready: false,
  created_at: t0.toISOString(),
  finished_at: at8(194).toISOString(),
  console_url: `${CONSOLE}/8`,
  stages: [
    stage('validation', 'passed', null, at8(0), 3_000),
    stage('build', 'passed', null, at8(3), 121_000),
    stage('resources', 'passed', null, at8(124), 3_000),
    stage('config_secrets', 'passed', null, at8(127), 2_000),
    stage('workers', 'failed', '10 of 11 up', at8(129), 65_000),
    stage('routes_tls', 'pending', null, at8(194), null),
  ],
  error: { stage: 'workers', worker: 'search', code: 'WORKERS_NOT_READY', hint: '', action: null },
  log_tail: ['search  Error: REDIS_URL is not set'],
  failure: {
    code: 'WORKERS_NOT_READY',
    stage: 'workers',
    worker: 'search',
    title: 'The workers did not become ready',
    hint: null,
    log_tail: ['search  Error: REDIS_URL is not set'],
  },
}

// #7 serves: the last deploys' stage times are what a stage "usually" takes (the address: 12 s).
const t7 = at(15, 40)
const dep7: Deploy = {
  ...DEPLOY_BASE,
  id: 'dep-7',
  number: 7,
  environment_id: DEV.id,
  commit: { sha: 'e41b9c07a1b2c3d4e5f60718293a4b5c6d7e8f90', message: 'Search: rank by stars' },
  type: 'push',
  pr: null,
  status: 'ready',
  outcome: 'ready',
  approved_by_worker: false,
  checked_ready: true,
  created_at: t7.toISOString(),
  finished_at: new Date(t7.getTime() + 200_000).toISOString(),
  console_url: `${CONSOLE}/7`,
  stages: [
    stage('validation', 'passed', null, t7, 3_000),
    stage('build', 'passed', null, t7, 120_000),
    stage('resources', 'passed', null, t7, 3_000),
    stage('config_secrets', 'passed', null, t7, 2_000),
    stage('workers', 'passed', '11 of 11 ready', t7, 24_000),
    stage('routes_tls', 'passed', null, t7, 12_000),
  ],
}

const listed = (d: Deploy, user: string, current: boolean) => ({
  id: d.id,
  number: d.number,
  environment_id: DEV.id,
  type: d.type,
  status: d.status,
  status_detail: null,
  current,
  commit: { sha: d.commit.sha, branch: 'dev', message: d.commit.message },
  stages: [],
  error: null,
  rollback_of: null,
  replaced_by: null,
  triggered_by: { user_id: user, api_key_id: null },
  created_at: d.created_at,
  started_at: d.created_at,
  finished_at: d.finished_at,
})

export const diagnosis: DiagnosisView = {
  diagnosis: {
    diagnosis: {
      state: 'done',
      result: {
        kind: 'likely_cause',
        cause: {
          text: 'src/search/cache.ts, new in 5d0e3aa, opens a Redis client from REDIS_URL as the worker starts. dev has no variable with that name, so search exits before it registers its functions.',
          evidence_ids: ['ev-log', 'ev-file'],
        },
        next_step: 'Set REDIS_URL in dev, then deploy #8 again.',
      },
    },
    evidence: [
      {
        id: 'ev-log',
        observed_at: at(16, 12, 31).toISOString(),
        locator: { kind: 'log', timestamp_ns: at(16, 12, 31).getTime() * 1e6, source: 'worker', worker: 'search' },
        excerpt: 'search  Error: REDIS_URL is not set',
      },
      {
        id: 'ev-file',
        observed_at: at(16, 12, 40).toISOString(),
        locator: { kind: 'file', commit: SHA, path: 'src/search/cache.ts', lines: { start: 7, end: 9 } },
        excerpt:
          "import { createClient } from 'redis'\nconst cache = createClient({ url: process.env.REDIS_URL })\nawait cache.connect()",
      },
    ],
  },
}

// The environment's 14 names, none of them REDIS_URL.
export const variableNames = [
  'DATABASE_URL',
  'LOG_LEVEL',
  'SESSION_SECRET',
  'GITHUB_TOKEN',
  'STORAGE_BUCKET',
  'STORAGE_REGION',
  'RESEND_API_KEY',
  'SENTRY_DSN',
  'REGISTRY_ORIGIN',
  'RATE_LIMIT',
  'SEARCH_INDEX',
  'WEBHOOK_SECRET',
  'CACHE_TTL',
  'FEATURE_FLAGS',
]

const status: Status = { ...base, project: devProject, check: null, deploys: [dep8, dep7] }

const nextDiagnosis: Board = {
  status,
  context: { at: 'env', env: DEV.id, deploy: 'dep-8' },
  cloud: {
    [apiPath('/deployments', DEV.id)]: {
      deployments: [listed(dep8, 'u-bruno', false), listed(dep7, 'u1', true)],
      next_cursor: null,
    },
    [`/teams/${TEAM.id}/members`]: {
      members: [{ user: { id: 'u-bruno', email: 'bruno@example.com', name: 'bruno' } }],
    },
    [apiPath('/deployments/dep-8/diagnoses', DEV.id)]: diagnosis,
    [apiPath('/variables', DEV.id)]: {
      variables: variableNames.map((name) => ({
        name,
        type: 'variable',
        value: 'x',
        status: 'set',
        required_by: [],
        applies: null,
        updated_at: null,
      })),
    },
  },
}

export const boards = { 'next-diagnosis': nextDiagnosis }
