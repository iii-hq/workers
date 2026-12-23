import { heldElsewhere } from './CheckStage'
import { needsAction, planHeld } from './model'
import type { Route } from './route'
import type { Deploy } from './types'

/**
 * Where a deployment opens, from every list that shows one. One that is held or still running opens the Deploy
 * screen (it has Confirm, Check and Cancel); any other opens its record. A held one this page started and checked
 * keeps the Deploy screen's Confirm. One the worker has no checked flow for (a console push it never saw) whose plan
 * does not block it opens as Review plan (`review`): its plan is read and approved there.
 */
export function openDeploy(
  d: Pick<Deploy, 'id' | 'environment_id' | 'outcome' | 'status'> &
    Partial<Pick<Deploy, 'check_id' | 'approved_by_worker' | 'from_console' | 'error'>>,
): Route {
  const on = needsAction(d as Deploy) || d.outcome === 'running'
  if (heldElsewhere(d as Deploy) && !planHeld(d as Deploy))
    return { at: 'deploy', env: d.environment_id, deploy: d.id, review: true }
  return { at: on ? 'deploy' : 'env', env: d.environment_id, deploy: d.id }
}
