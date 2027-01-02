import { needsAction, planHeld } from './model'
import type { Route } from './route'
import type { Deploy } from './types'

/**
 * A deployment iii cloud holds for confirmation that is not this page's: the worker's own markers on the record
 * (a `check_id`, or the flag it sets when it approved or created it) say it started it. A matching commit proves
 * nothing: a push by hand of the checked commit was planned before this check and may differ from its plan, so it
 * is not ours to confirm here. A held one without the markers is "elsewhere": it locks nothing, and deploying from
 * the check replaces it. A held one that is ours is confirmed on its own screen.
 */
export const heldElsewhere = (d: Deploy) =>
  needsAction(d) && !(d.check_id || d.approved_by_worker || d.from_console === false)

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
