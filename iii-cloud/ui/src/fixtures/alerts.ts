// Alert1 and Phone-Alert of the canvas: what iii cloud says over any screen. Registry's dev failed #20 at Build while it
// still serves #17, production's #22 waits for the person, and activity-report's production engine is restarting.

import type { CloudAlert } from '../types'
import { type Board, T } from './base'
import { boards as start } from './start'

const DEV = '3d9e1f20-7a4b-4c58-9e16-2b0a4c6d8e10'
const PROD = '6f2a8c40-1b3d-4e75-8a92-5c7e9b1d3f21'
const REPORT_PROD = 'b4c6e8a0-2d4f-4a61-9b83-7d9f1a3c5e42'

export const alerts: CloudAlert[] = [
  {
    id: 'failed:dep-20',
    environment_id: DEV,
    cloud_project_id: 'proj-registry',
    project: 'registry',
    environment: 'dev',
    kind: 'failed',
    deployment: { id: 'dep-20', number: 20 },
    title: '#20 failed at Build',
    detail: 'Pulling rust:1.91 timed out after 10 min. dev still serves #17.',
    at: T(0),
  },
  {
    id: 'needs_action:dep-22',
    environment_id: PROD,
    cloud_project_id: 'proj-registry',
    project: 'registry',
    environment: 'production',
    kind: 'needs_action',
    deployment: { id: 'dep-22', number: 22 },
    title: '#22 waits for your action',
    detail: 'iii cloud holds it until you approve or cancel it.',
    at: T(2),
  },
  {
    id: `engine:${REPORT_PROD}:${T(1)}`,
    environment_id: REPORT_PROD,
    cloud_project_id: 'proj-activity-report',
    project: 'activity-report',
    environment: 'production',
    kind: 'engine_restarting',
    deployment: null,
    title: "production's engine is restarting",
    detail: 'production serves #56 again when it is back.',
    at: T(1),
  },
]

/** A worker that keeps restarting: kept apart from the board's three, which the overlay tests count. */
export const crashloop: CloudAlert = {
  id: `crashloop:${DEV}:${T(1)}`,
  environment_id: DEV,
  cloud_project_id: 'proj-registry',
  project: 'registry',
  environment: 'dev',
  kind: 'crashloop',
  deployment: null,
  title: 'api keeps restarting on dev',
  detail: 'api restarted 7 times, and calls to it fail while it restarts.',
  at: T(1),
}

/** The overlay over a screen (the harness draws the page behind it). */
export const boards: Record<string, Board & { alerts: CloudAlert[] }> = {
  'alerts-overlay': { ...start.start, alerts },
}
