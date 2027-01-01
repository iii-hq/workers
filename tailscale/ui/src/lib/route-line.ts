export type RouteLineInput = {
  route: string
  exit_nodes: string[]
  on_down: 'fail-closed' | 'fail-over'
  locked: boolean
  state?: {
    up: boolean
    reason?: string | null
    confined?: boolean
    cause?: 'started' | 'exit-node-down' | 'exit-node-back' | 'switched-over' | 'switched-back' | 'probe-failed' | 'by-hand' | 'outside'
    exit_node: { name: string; online: boolean; in_use: boolean }
    exit_nodes?: { name: string; online: boolean | null }[]
  } | null
}

export function routeLine(route: RouteLineInput, expanded = false) {
  const { state, locked, exit_nodes: names } = route
  const result = !state ? 'Not checked yet' : state.up ? 'Up' : 'Down'
  const active = state?.up && state.exit_node.in_use ? state.exit_node.name : null
  const confined = state?.confined === true
  const detail = active && active !== names[0]
    ? route.on_down === 'fail-over' && state?.cause === 'switched-over'
      ? 'On a backup exit node'
      : 'Not its first exit node'
    : null

  // The single exit_node can be the one the route is waiting for, even before it has seen any peers.
  const online = new Map(state?.exit_nodes?.map((node) => [node.name, node.online]))
  const shown = expanded || names.length <= 3 ? names : names.filter((name, index) => index === 0 || name === active)
  const nodes = shown.map((name) => {
    const label = name === active ? 'in use' : online.get(name) === false ? 'offline' : active ? 'not in use' : null
    return { name, label }
  })
  const more = names.length - nodes.length
  // The one the line is drawn to: the others stand above and below it in their order.
  const main = Math.max(0, shown.indexOf(active ?? names[0]))
  const sentence = [
    `${route.route} is ${result.toLowerCase()}`,
    active && `leaves through ${active}`,
    detail?.toLowerCase(),
    locked && 'locked',
    confined && 'confined',
    ...nodes.filter((node) => node.name !== active).map(({ name, label }) => label ? `${name} ${label}` : name),
    more && `${more} more exit nodes`,
  ].filter(Boolean).join(', ')

  return {
    name: route.route,
    locked,
    confined,
    nodes,
    main,
    more,
    result,
    detail,
    sentence: `${sentence}.`,
    reason: result === 'Down' ? state?.reason : null,
    note: [
      result === 'Down' && 'It refuses requests while it is down.',
      confined && 'Its node cannot connect past its exit node.',
    ].filter(Boolean).join(' ') || null,
  }
}
