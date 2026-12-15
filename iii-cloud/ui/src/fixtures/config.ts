// Configuration history (Config1, Phone-Config): activity-report production's versions, one Failed and one Pending
// beside them, and registry dev, which has none. No names or e-mails: `applied_by` is an id, 'u1' the person.

import type { Status, Values } from '../types'
import { apiPath, type Board, base, check, DEPLOY_BASE, ENV, project } from './base'
import { devSecretValues } from './settings'

const PROD_CONSOLE = 'https://cloud.iii.dev/iii/activity-report/production'

const D = (number: number) => `dep-activity-${number}`
const version = (
  number: number,
  status: 'good' | 'failed' | 'pending',
  deploy: number,
  by: string | null,
  at: string,
  restarts: string[],
) => ({ number, status, deployment_id: D(deploy), applied_by: by, applied_at: at, restarts })

// 19 Nov 14:23 and 17 Nov 11:27 in São Paulo.
const v1 = version(1, 'good', 46, 'u1', '2026-11-17T14:27:00Z', ['ui'])
const v2 = version(2, 'good', 53, 'u1', '2026-11-19T17:23:00Z', ['app'])
const v3 = version(3, 'failed', 55, 'u2', '2026-11-24T13:05:00Z', ['app', 'jobs'])
// Nobody applied it by name (applied_by null): the row says no "by".
const v4 = version(4, 'pending', 58, null, '2026-11-26T18:40:00Z', ['app'])

const change = (worker: string, key: string, before: unknown, after: unknown) => ({ worker, key, before, after })
const http = change('ade', 'http_host', null, '0.0.0.0')
const db = change('activity-report', 'database', null, 'primary')

const deploy = (n: number, sha: string) => ({
  ...DEPLOY_BASE,
  id: D(n),
  number: n,
  environment_id: ENV.id,
  commit: { sha: sha.padEnd(40, '0'), message: `Deploy ${n}` },
  status: 'ready' as const,
  outcome: 'ready' as const,
  pr: null,
  console_url: `${PROD_CONSOLE}/deployments/${n}`,
})

export const activityStatus: Status = {
  ...base,
  project: {
    ...project(true),
    path: '/home/you/workspaces/activity-report',
    repository: 'iii-hq/activity-report',
    cloud_project: { id: 'p2', name: 'activity-report', slug: 'activity-report' },
    environment: { ...ENV, manifest: 'worker-compose.yaml', url: null },
    environments: [ENV],
  },
  check: { ...check(true, false), environment_id: ENV.id },
  deploys: [deploy(58, '7c72cca'), deploy(55, '5d1a2b3'), deploy(53, '7c72cca'), deploy(46, '3a4b5c6')],
}

const none: Values = {
  ...devSecretValues,
  environment_id: ENV.id,
  environment: ENV.name,
  manifest: 'worker-compose.yaml',
  items: [],
}
const at = (n: number, against?: number) => apiPath(`/config/versions/${n}/diff${against ? `?against=${against}` : ''}`)
const diffs = {
  [at(1)]: { from: 0, to: 1, changes: [db] },
  [at(2)]: { from: 1, to: 2, changes: [http] },
  [at(2, 1)]: { from: 1, to: 2, changes: [http] },
  [at(3)]: {
    from: 2,
    to: 3,
    changes: [change('ade', 'http_host', '0.0.0.0', '127.0.0.1'), change('jobs', 'concurrency', 2, 8)],
  },
  [at(4)]: {
    from: 3,
    to: 4,
    changes: [change('ade', 'http_host', '127.0.0.1', '0.0.0.0'), change('ade', 'tls', true, null)],
  },
  [at(4, 1)]: { from: 1, to: 4, changes: [http, change('jobs', 'concurrency', null, 8)] },
}

const history = (versions: unknown[]): Board => ({
  status: activityStatus,
  context: { at: 'secrets', env: ENV.id },
  values: none,
  cloud: {
    [apiPath('/variables')]: { variables: [] },
    [apiPath('/config/versions')]: { versions },
    // What `/config` says is current (Restore expects it).
    [apiPath('/config')]: { version: 2, draft_changed: false, workers: [] },
    ...diffs,
  },
})

export const boards = {
  // The board's two versions.
  'config-history': history([v2, v1]),
  'config-history-phone': { ...history([v2, v1]), width: 390 },
  // A Pending and a Failed one above them.
  'config-history-states': history([v4, v3, v2, v1]),
}
