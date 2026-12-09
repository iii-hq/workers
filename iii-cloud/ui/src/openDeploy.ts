import { needsAction } from './model'
import type { Route } from './route'
import type { Deploy } from './types'

/**
 * Where a deployment opens, from every list that shows one. One that is held or still running opens the Deploy
 * screen (it has Confirm, Check and Cancel); any other opens its record.
 */
export function openDeploy(d: Pick<Deploy, 'id' | 'environment_id' | 'outcome' | 'status'>): Route {
  const on = needsAction(d as Deploy) || d.outcome === 'running'
  return { at: on ? 'deploy' : 'env', env: d.environment_id, deploy: d.id }
}
