// Home fixtures of round H2: every open hand-off of every project, a held deployment with no origin, and a status
// with nothing waiting, all on the Home board (release-control in use, billing / registry-2 / docs-site recent).

import type { AgentRun, RunningDeploy, Status } from '../types'
import { agent, DEPLOY_BASE } from './base'
import { boards } from './start'

export const home = boards.home
export const folder = (name: string) => `/home/you/workspaces/${name}`
const hoursAgo = (h: number) => new Date(Date.now() - h * 3_600_000).toISOString()
const minAgo = (m: number) => new Date(Date.now() - m * 60_000).toISOString()

export { hoursAgo, minAgo }

/** An open hand-off of one project's environment (billing's dev unless said otherwise). */
export const agentRun = (state: AgentRun['state'], over: Partial<AgentRun> = {}): AgentRun => ({
  ...agent(state),
  handoff_id: 'ho-b',
  environment_id: 'e-billing-dev',
  path: folder('billing'),
  cloud_project_id: 'p-billing',
  ...over,
})

/** The Home board with nothing of its own waiting: no values, no agent, no check, nothing held. */
export const quiet = (over: Partial<Status> = {}): Status => ({
  ...home.status,
  secrets: [],
  agent: null,
  check: null,
  running_deploys: [],
  agents: [],
  ...over,
})

/** A deployment iii cloud holds that the worker never knew the origin of: no project, no folder, no name. */
export const heldNoOrigin = (envId: string, n: number): RunningDeploy => ({
  deploy: {
    ...DEPLOY_BASE,
    id: `dep-held-${n}`,
    number: n,
    environment_id: envId,
    status: 'needs_action',
    outcome: 'running',
    created_at: hoursAgo(14),
    finished_at: null,
    stages: [],
  },
  cloud_project_id: null,
  project_name: null,
  repository: null,
  environment_name: null,
  path: null,
})
