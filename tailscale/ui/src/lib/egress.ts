import type { ExtensionIii, PanelContextEvent } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'

/** An egress route, as `tailscale::egress::routes::list` returns it. */
export type RouteSummary = {
  route: string
  exit_nodes: string[]
  on_down: 'fail-closed' | 'fail-over'
  locked: boolean
  proxy: string
  http_proxy?: string | null
  state?: {
    up: boolean
    reason?: string | null
    exit_node: { name: string; online: boolean; in_use: boolean }
  } | null
}

/** An exit node the route's own node sees. */
export type RouteExitNode = {
  name: string
  dns_name: string
  addresses: string[]
  online: boolean
  in_use: boolean
  listed_as?: string | null
}

/** What a route's own node sees; `reason` says why it could not be asked. */
export type SeenNodes = { nodes: RouteExitNode[]; reason: string | null }

type Bus = Pick<ExtensionIii, 'call'>

export async function readRoutes(iii: Bus): Promise<RouteSummary[]> {
  const { routes } = await iii.call<{ routes: RouteSummary[] }>('tailscale::egress::routes::list', {})
  return routes
}

/** Asks the route's node, which can take a while when its daemon hangs. Never rejects. */
export async function readExitNodes(iii: Bus, route: string): Promise<SeenNodes> {
  try {
    const seen = await iii.call<{ exit_nodes: RouteExitNode[]; reason?: string | null }>(
      'tailscale::egress::exit-nodes::list',
      { route },
      { timeoutMs: 60_000 },
    )
    return { nodes: seen.exit_nodes, reason: seen.reason ?? null }
  } catch (cause) {
    return { nodes: [], reason: errorMessage(cause) }
  }
}

/** What names the node in a route's settings: one machine on the tailnet, unlike its host name. */
export function nodeId(node: RouteExitNode): string {
  return node.dns_name || node.addresses[0] || node.name
}

/** The route's exit nodes with `node` first and the others after it, in their order. */
export function withFirst(exitNodes: readonly string[], node: RouteExitNode): string[] {
  const listed = node.listed_as ?? null
  return [listed ?? nodeId(node), ...exitNodes.filter((name) => name !== listed)]
}

/** A request to show the egress routes, and one of them; `id` is new each time. */
export type RouteFocus = { id: number; route: string | null }

/** `host.panels.open({ pageId: 'tailscale', context: { section: 'egress-routes', route } })`. */
export function routeFocusOf(event: PanelContextEvent | undefined): RouteFocus | null {
  const context = event?.context
  if (!event || !context || typeof context !== 'object' || Array.isArray(context)) return null
  if (context.section !== 'egress-routes') return null
  return { id: event.id, route: typeof context.route === 'string' ? context.route : null }
}
