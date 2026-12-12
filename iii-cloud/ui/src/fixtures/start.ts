// Start boards (§3 of the navigation plan): the projects on this machine.
// registry is in use (production serves #40); billing is a recent project of team acme whose dev is deploying #8;
// registry-3's environment is gone (its row shows production); old was deleted in iii cloud; registry-eu is
// another cloud project of this folder whose last deploy failed.

import type { CloudDeployment, Deploy, RecentProject, RunningDeploy, Status } from '../types'
import { agent, type Board, base, check, connected, DEPLOY_BASE, ENV, project, request, T, TEAM } from './base'
import { cloudDeploy, DEV, health, LIVE_SHA, home as manageHome, members } from './manage'

export const ACME = { id: 't2', name: 'acme', slug: 'acme' }

export const billing: RecentProject = {
  path: '/home/you/workspaces/billing',
  repository: 'iii-hq/billing',
  cloud_project_id: 'p-billing',
  cloud_project_name: 'billing',
  team_id: ACME.id,
  team_name: ACME.name,
  environment_id: 'e-billing-dev',
  environment_name: 'dev',
  mode: 'checkout',
  used_at: T(60),
}
/** An older entry: no team id, and its environment is gone from iii cloud. */
export const registry3: RecentProject = {
  path: '/home/you/workspaces/registry-3',
  repository: 'iii-hq/registry',
  cloud_project_id: 'p-r3',
  cloud_project_name: 'registry-3',
  team_name: TEAM.name,
  environment_id: 'e-r3-gone',
  environment_name: 'staging',
  mode: 'worktree',
  used_at: T(120),
}
export const old: RecentProject = {
  path: '/home/you/workspaces/old',
  repository: 'iii-hq/old',
  cloud_project_id: 'p-old',
  cloud_project_name: 'old',
  team_id: TEAM.id,
  team_name: TEAM.name,
  environment_id: 'e-old',
  mode: 'worktree',
  used_at: T(600),
}

const p = project(true)
export const startStatus: Status = {
  ...base,
  check: null,
  connection: {
    ...connected,
    user: { id: 'u1', email: 'ana@example.com', name: null },
    teams: [
      { ...TEAM, role: 'member' },
      { ...ACME, role: 'owner' },
    ],
  },
  project: {
    ...p,
    cloud_projects: [
      { ...p.cloud_project!, team: { id: TEAM.id, name: TEAM.name } },
      { id: 'p-eu', name: 'registry-eu', slug: 'registry-eu', team: { id: TEAM.id, name: TEAM.name } },
    ],
  },
  // Newest first, with billing twice (the same folder and project is one row).
  recent_projects: [billing, { ...billing, used_at: T(900) }, registry3, old],
}

const env = (id: string, name: string, production = false) => ({ id, name, production, status: 'active' })

export const startCloud: Record<string, unknown> = {
  [`/teams/${TEAM.id}/environments/${ENV.id}/deployments`]: {
    deployments: [
      { ...cloudDeploy(40, '1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b', '', 'ready', 120, null), current: true },
    ],
  },
  [`/teams/${ACME.id}/projects/p-billing/environments`]: {
    environments: [env('e-billing-dev', 'dev'), env('e-billing-prod', 'production', true)],
  },
  [`/teams/${ACME.id}/environments/e-billing-dev/deployments`]: {
    deployments: [
      cloudDeploy(8, 'b1b2b3b4b5b6b7b8b9b0', 'Invoices', 'in_progress', 2, null),
      { ...cloudDeploy(7, 'a1b2c3d4e5f6a7b8c9d0', 'Taxes', 'ready', 120, null), current: true },
    ],
  },
  [`/teams/${ACME.id}/environments/e-billing-prod/deployments`]: { deployments: [] },
  [`/teams/${TEAM.id}/projects/p-r3/environments`]: { environments: [env('e-r3-prod', 'production', true)] },
  [`/teams/${TEAM.id}/environments/e-r3-prod/deployments`]: { deployments: [] },
  // p-old answers 404: deleted, restorable until 3 Dec.
  [`/teams/${TEAM.id}/deletions`]: {
    deletions: [
      {
        kind: 'project',
        project: { id: 'p-old' },
        restorable: true,
        restorable_until: new Date(Date.UTC(2026, 11, 3, 12)).toISOString(),
      },
    ],
  },
  [`/teams/${TEAM.id}/projects/p-eu/environments`]: { environments: [env('e-eu', 'eu', true)] },
  [`/teams/${TEAM.id}/environments/e-eu/deployments`]: {
    deployments: [cloudDeploy(3, 'c1c2c3c4c5c6c7c8c9c0', 'Region', 'failed', 10, null)],
  },
}

// ── Home (canvas "Home1-Home", "Home2-Selector", "Home3-NewEnv") ──
// The boards' own projects: registry-2 (dev serves #6; production not deployed), billing (dev is deploying #13),
// release-control (production serves #21; test is waiting on the person) and docs-site (production not deployed).
// Times are today's clock, as the boards read: "as of 14:40", #6 at 14:34, #13 at 14:37.

const at = (h: number, m: number, sec = 0) => {
  const d = new Date()
  d.setHours(h, m, sec, 0)
  return d
}
export const AS_OF = at(14, 40)

const cloudEnv = (id: string, name: string, production: boolean, branch = production ? 'main' : 'develop') => ({
  id,
  name,
  production,
  branch,
  status: 'active',
})
const R2_DEV = { ...DEV, branch: 'develop' }
const BILLING_PROD = cloudEnv('e-billing-prod', 'production', true)
const BILLING_DEV = cloudEnv('e-billing-dev', 'dev', false)
const RC_PROD = cloudEnv('e-rc-prod', 'production', true)
const RC_TEST = cloudEnv('e-rc-test', 'test', false)
const DOCS_PROD = cloudEnv('e-docs-prod', 'production', true)

const NAMES = ['validation', 'build', 'config_secrets', 'workers', 'routes_tls']
/** What each of the five stages took, in ms: Plan, Build, Database and secrets, Workers, Address. */
type Took = [number, number, number, number, number]
const stagesOf = (start: Date, took: Took, running = false) => {
  let cursor = start.getTime()
  return NAMES.map((name, i) => {
    const from = cursor
    if (running && i === 3)
      return { name, status: 'in_progress', started_at: new Date(from).toISOString(), finished_at: null }
    if (running && i === 4) return { name, status: 'pending', started_at: null, finished_at: null }
    cursor += took[i]
    return {
      name,
      status: 'passed',
      started_at: new Date(from).toISOString(),
      finished_at: new Date(cursor).toISOString(),
    }
  })
}
const sum = (t: Took) => t.reduce((a, b) => a + b, 0)

/** A deployment as iii cloud lists it, started at `start` with its five stages timed. */
const dep = (
  n: number,
  envId: string,
  sha: string,
  start: Date,
  took: Took,
  extra: Partial<CloudDeployment> = {},
): CloudDeployment => ({
  id: `dep-${envId}-${n}`,
  number: n,
  environment_id: envId,
  type: 'manual',
  status: 'ready',
  current: false,
  commit: { sha, branch: 'main', message: '' },
  triggered_by: { user_id: 'u1', api_key_id: null },
  created_at: start.toISOString(),
  started_at: start.toISOString(),
  finished_at: new Date(start.getTime() + sum(took)).toISOString(),
  stages: stagesOf(start, took),
  ...extra,
})

const R2_6 = dep(6, R2_DEV.id, LIVE_SHA, at(14, 34), [3000, 130000, 6000, 44000, 11000], { current: true })
const R2_5 = dep(
  5,
  R2_DEV.id,
  'd738d2f0a1b2c3d4e5f60718293a4b5c6d7e8f90',
  at(2, 18),
  [3000, 118000, 5000, 55000, 11000],
  {
    status: 'replaced',
  },
)
const B_13 = dep(
  13,
  BILLING_DEV.id,
  'b13b2b3b4b5b6b7b8b9b0b1b2b3b4b5b6b7b8b9b',
  at(14, 37),
  [3000, 140000, 5000, 0, 0],
  {
    status: 'in_progress',
    finished_at: null,
    stages: stagesOf(at(14, 37), [3000, 140000, 5000, 0, 0], true),
  },
)
const B_12 = dep(
  12,
  BILLING_PROD.id,
  'a12b2b3b4b5b6b7b8b9b0b1b2b3b4b5b6b7b8b9b',
  at(11, 2),
  [3000, 101000, 4000, 42000, 11000],
  {
    current: true,
    type: 'push',
    triggered_by: { user_id: null, api_key_id: null },
  },
)
const RC_21 = dep(
  21,
  RC_PROD.id,
  'c21b2b3b4b5b6b7b8b9b0b1b2b3b4b5b6b7b8b9b',
  at(11, 48),
  [3000, 98000, 6000, 40000, 10000],
  {
    current: true,
    type: 'push',
    triggered_by: { user_id: null, api_key_id: null },
  },
)
const RC_TEST_HELD = dep(1, RC_TEST.id, 'e1b2b3b4b5b6b7b8b9b0b1b2b3b4b5b6b7b8b9b0', at(14, 20), [3000, 0, 0, 0, 0], {
  status: 'needs_action',
  finished_at: null,
  stages: [],
})

const folder = (name: string) => `/home/you/workspaces/${name}`
const recent = (
  name: string,
  team: { id: string; name: string },
  cp: string,
  env: { id: string; name: string },
  minutes: number,
  repository = `iii-hq/${name}`,
): RecentProject => ({
  path: folder(name === 'registry-2' ? 'registry' : name),
  repository,
  cloud_project_id: cp,
  cloud_project_name: name,
  team_id: team.id,
  team_name: team.name,
  environment_id: env.id,
  environment_name: env.name,
  mode: 'worktree',
  used_at: T(minutes),
})
const R2_RECENT = recent('registry-2', TEAM, 'p-reg2', R2_DEV, 1, 'iii-hq/registry')
const BILLING_RECENT = recent('billing', ACME, 'p-billing', BILLING_DEV, 10)
const RC_RECENT = recent('release-control', TEAM, 'p-rc', RC_TEST, 20)
const DOCS_RECENT = recent('docs-site', TEAM, 'p-docs', DOCS_PROD, 30)

const roles = (email: string, role: string) => ({
  ...connected,
  user: { id: email.startsWith('ana') ? 'u1' : 'u-bruno', email, name: null },
  teams: [
    { ...TEAM, role },
    { ...ACME, role: 'member' },
  ],
})

type Pick = {
  name: string
  slug: string
  id: string
  path: string
  repository: string
  envs: ReturnType<typeof cloudEnv>[]
  selected: ReturnType<typeof cloudEnv>
  url: string | null
}
const R2: Pick = {
  name: 'registry-2',
  slug: 'registry-2',
  id: 'p-reg2',
  path: folder('registry'),
  repository: 'iii-hq/registry',
  envs: [{ ...cloudEnv(ENV.id, 'production', true) }, { ...cloudEnv(DEV.id, 'dev', false, 'develop') }],
  selected: cloudEnv(DEV.id, 'dev', false, 'develop'),
  url: 'https://registry-2-dev.iii.cloud',
}
const RC: Pick = {
  name: 'release-control',
  slug: 'release-control',
  id: 'p-rc',
  path: folder('release-control'),
  repository: 'iii-hq/release-control',
  envs: [RC_PROD, RC_TEST],
  selected: RC_TEST,
  url: null,
}

/** The project in use: its environments, the one selected, the folder it was taken up from. */
const inUse = (c: Pick): NonNullable<Status['project']> => {
  const p = project(true)
  return {
    ...p,
    path: c.path,
    repository: c.repository,
    default_branch: 'main',
    checkout: { ...p.checkout, changed_files: [], not_served: null },
    cloud_project: { id: c.id, name: c.name, slug: c.slug },
    cloud_projects: [{ id: c.id, name: c.name, slug: c.slug, team: { id: TEAM.id, name: TEAM.name } }],
    environments: c.envs.map(({ id, name, production, branch }) => ({
      id,
      name,
      production,
      branch,
      manifest: 'worker-compose.yaml',
    })),
    environment: { ...c.selected, manifest: 'worker-compose.yaml', url: c.url },
    workspace: { mode: 'worktree', path: `${c.path}-iii-cloud`, branch: `iii-cloud/ready-${c.selected.name}` },
  }
}

const running = (d: CloudDeployment, project: string, cp: string, env: string, path: string): RunningDeploy => ({
  deploy: {
    ...DEPLOY_BASE,
    id: d.id,
    number: d.number,
    environment_id: d.environment_id,
    status: d.status as Deploy['status'],
    outcome: 'running',
    created_at: d.created_at,
    finished_at: null,
    stages: (d.stages ?? []).map((x) => ({
      detail: null,
      ...x,
      started_at: x.started_at ?? null,
      finished_at: x.finished_at ?? null,
    })),
  },
  cloud_project_id: cp,
  project_name: project,
  repository: `iii-hq/${project}`,
  environment_name: env,
  path,
})

const homeCloud: Record<string, unknown> = {
  [`/teams/${TEAM.id}/projects/p-reg2/environments`]: { environments: R2.envs },
  [`/teams/${TEAM.id}/environments/${ENV.id}/deployments`]: { deployments: [] },
  [`/teams/${TEAM.id}/environments/${DEV.id}/deployments`]: { deployments: [R2_6, R2_5] },
  [`/teams/${ACME.id}/projects/p-billing/environments`]: { environments: [BILLING_PROD, BILLING_DEV] },
  [`/teams/${ACME.id}/environments/${BILLING_DEV.id}/deployments`]: { deployments: [B_13] },
  [`/teams/${ACME.id}/environments/${BILLING_PROD.id}/deployments`]: { deployments: [B_12] },
  [`/teams/${TEAM.id}/projects/p-rc/environments`]: { environments: [RC_PROD, RC_TEST] },
  [`/teams/${TEAM.id}/environments/${RC_PROD.id}/deployments`]: { deployments: [RC_21] },
  [`/teams/${TEAM.id}/environments/${RC_TEST.id}/deployments`]: { deployments: [] },
  [`/teams/${TEAM.id}/projects/p-docs/environments`]: { environments: [DOCS_PROD] },
  [`/teams/${TEAM.id}/environments/${DOCS_PROD.id}/deployments`]: { deployments: [] },
  [`/teams/${TEAM.id}/environments/${DEV.id}/health`]: health,
  [`/teams/${TEAM.id}/members`]: members,
}
const billing13 = running(B_13, 'billing', 'p-billing', 'dev', folder('billing'))

const homeBase: Status = {
  ...base,
  check: null,
  deploys: [],
  refreshed_at: AS_OF.toISOString(),
  running_deploys: [billing13],
}

// Home: release-control is the project in use, so what its check waits for (3 values) and what the agent does
// meanwhile (4 problems) are known; another project's check is never read.
const problem = (n: number) => ({
  id: `p${n}`,
  source: 'check_here' as const,
  code: 'LOCK_MISSING',
  cloud_code: null,
  severity: 'block' as const,
  owner: 'agent' as const,
  title: `Problem ${n}`,
  detail: null,
  file: null,
  line: null,
  excerpt: null,
  fix: null,
})
const homeStatus: Status = {
  ...homeBase,
  connection: roles('ana@example.com', 'member'),
  project: inUse(RC),
  recent_projects: [R2_RECENT, BILLING_RECENT, DOCS_RECENT],
  secrets: ['DATABASE_URL', 'SESSION_SECRET', 'STRIPE_KEY'].map((n) => ({
    ...request(n, 'ask', 'waiting', ''),
    environment_id: RC_TEST.id,
  })),
  agent: agent('working'),
  check: { ...check(false, false), environment_id: RC_TEST.id, problems: [1, 2, 3, 4].map(problem) },
}

// Home2: registry-2 is in use, dev selected, and the person is a Member: New environment is off. release-control's
// test waits on a held deployment (the cloud's own word for needing the person).
const selectorStatus: Status = {
  ...manageHome,
  connection: roles('ana@example.com', 'member'),
  project: inUse(R2),
  recent_projects: [BILLING_RECENT, RC_RECENT, DOCS_RECENT],
  refreshed_at: AS_OF.toISOString(),
  running_deploys: [billing13, running(RC_TEST_HELD, 'release-control', 'p-rc', 'test', folder('release-control'))],
}

// Home3: the same page for an Admin, with the dialog open and "staging" typed.
const newEnvStatus: Status = {
  ...selectorStatus,
  connection: roles('bruno@example.com', 'admin'),
}

const selectorCloud: Record<string, unknown> = {
  ...homeCloud,
  [`/teams/${TEAM.id}/environments/${RC_TEST.id}/deployments`]: { deployments: [RC_TEST_HELD] },
}
const R2_ENV = { at: 'env' as const, env: DEV.id }

export const boards = {
  start: { status: startStatus, context: { at: 'start' }, cloud: startCloud } satisfies Board,
  'start-empty': {
    status: { ...base, project: null, check: null, recent_projects: [] },
    context: { at: 'start' },
  } satisfies Board,
  home: { status: homeStatus, context: { at: 'start' }, cloud: homeCloud } satisfies Board,
  'home-selector': { status: selectorStatus, context: R2_ENV, cloud: selectorCloud } satisfies Board,
  'home-new-env': {
    status: newEnvStatus,
    context: { ...R2_ENV, newEnv: 'staging' },
    cloud: selectorCloud,
    dialog: true,
  } satisfies Board,
}
