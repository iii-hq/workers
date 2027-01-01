/** The guard in force, as `tailscale::configuration` gives it: what the worker may change on its node. */
export type NodeGuard = { ports: number[]; allow: string[]; problem?: string | null }

/** `null` or nothing at all: no guard, or not known. The worker decides; the page only spares a click it surely refuses. */
type Guard = NodeGuard | null | undefined

/** A name of `allow`, for the calls this page makes. */
export type NodeAction =
  | 'account-switch'
  | 'bugreport'
  | 'cert'
  | 'down'
  | 'exit-node'
  | 'file-receive'
  | 'file-send'
  | 'funnel'
  | 'login'
  | 'logout'
  | 'prefs'
  | 'shields'
  | 'update'

/** Whether the guard refuses a change that needs all of `actions`. */
export function refuses(guard: Guard, ...actions: NodeAction[]): boolean {
  return guard != null && !actions.every((action) => guard.allow.includes(action))
}

export function refusesPort(guard: Guard, port: number): boolean {
  return guard != null && !guard.ports.includes(port)
}

/** What a `prefs::set` with this patch needs, as the worker's `prefs_actions` has it. */
export function prefsActions(patch: Record<string, unknown>): NodeAction[] {
  const actions: NodeAction[] = ['prefs']
  const routes = Array.isArray(patch.advertise_routes) ? patch.advertise_routes : []
  // Advertising a default route offers an exit node by another name.
  const offersExit = routes.some((route) => String(route).endsWith('/0'))
  if (offersExit || 'advertise_exit_node' in patch || 'exit_node_allow_lan_access' in patch) actions.push('exit-node')
  if ('shields_up' in patch) actions.push('shields')
  // Turning automatic updates off is an ordinary preference.
  if (patch.auto_update === true) actions.push('update')
  return actions
}

/** Why something is switched off. A guard with a mistake refuses what nobody meant it to, so that comes first. */
export function guardReason(guard: Guard, required = false): string {
  if (!guard?.problem) return "This worker's node_guard setting does not allow it, whoever asks."
  const restart = required ? ' and restart the worker' : ''
  return `The node guard has a mistake: ${guard.problem}. Whoever runs this machine can correct it in the worker's settings${restart}.`
}

/** Which ports can be published on, where a guard names them. */
export function portHint(guard: Guard): string | undefined {
  return guard?.ports.length ? `This worker may use ${guard.ports.join(', ')}.` : undefined
}
