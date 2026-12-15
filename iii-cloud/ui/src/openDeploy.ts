import { needsAction, planHeld } from './model'
import type { Route } from './route'
import type { Deploy } from './types'

/**
 * Where a deployment opens, from every list that shows one. One that is held or still running opens the Deploy
 * screen (it has Confirm, Check and Cancel); any other opens its record. A held one whose plan does not block it
 * opens as Review plan (`review`): its plan is read and approved there.
 */
export function openDeploy(d: Pick<Deploy, 'id' | 'environment_id' | 'outcome' | 'status'>): Route {
  const on = needsAction(d as Deploy) || d.outcome === 'running'
  if (on && needsAction(d as Deploy) && !planHeld(d as Deploy))
    return { at: 'deploy', env: d.environment_id, deploy: d.id, review: true }
  return { at: on ? 'deploy' : 'env', env: d.environment_id, deploy: d.id }
}
