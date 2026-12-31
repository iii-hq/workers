/** The MCP servers of the mcp-client worker, by name (`mcp::<name>::*`). */
import type { IiiClient } from '@/lib/iii-client'

export interface McpServerEntry {
  name: string
  /** Its address, or the command that starts it. */
  target: string
  /** What the server calls itself. */
  title?: string
  /** Turned off for the whole engine, on the MCP client page. */
  disabled: boolean
}

export async function listMcpServers(
  client: IiiClient,
): Promise<McpServerEntry[]> {
  const res = await client.call<{
    servers?: {
      name: string
      target?: string
      state?: string
      server_info?: { name?: string; title?: string | null } | null
    }[]
  }>('mcp-client::servers::list', {}, { timeoutMs: 10_000 })
  return (res?.servers ?? []).map((server) => {
    const title = server.server_info?.title || server.server_info?.name
    return {
      name: server.name,
      target: server.target ?? '',
      ...(title ? { title } : {}),
      disabled: server.state === 'disabled',
    }
  })
}
