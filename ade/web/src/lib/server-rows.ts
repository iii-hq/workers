/** The running servers as rows: one for each program, with its ports. */
import type { RunningServer } from '@/lib/backend/servers'

export interface ServerProgram {
  /** The same while the program restarts itself on its port. */
  key: string
  /** Its ports, sorted; they are one program and end together. */
  servers: [RunningServer, ...RunningServer[]]
}

/** Alike for what one stop ends: the group, else the ports that go together. */
function endsWith({ id, port, group, also_ends }: RunningServer): string {
  if (group) return group
  if (!also_ends?.length) return id
  return [port, ...also_ends].sort((a, b) => a - b).join()
}

/** One row for each program: IPv4 and IPv6, or two ports, are one. */
export function programsOf(servers: readonly RunningServer[]): ServerProgram[] {
  const programs = new Map<string, ServerProgram>()
  for (const server of [...servers].sort((a, b) => a.port - b.port)) {
    const { id, name, folder, session_id, started_at_ms } = server
    const same =
      started_at_ms === undefined
        ? id
        : JSON.stringify([
            name,
            folder,
            session_id,
            started_at_ms,
            endsWith(server),
          ])
    const program = programs.get(same)
    if (program) program.servers.push(server)
    else
      programs.set(same, {
        key: [session_id, folder, name, server.port].join('\0'),
        servers: [server],
      })
  }
  return [...programs.values()]
}

export function portsText(ports: readonly number[]): string {
  const sorted = [...new Set(ports)].sort((a, b) => a - b).map(String)
  const last = sorted.pop() ?? ''
  return sorted.length > 0 ? `${sorted.join(', ')} and ${last}` : last
}

/** "vite on 5173". */
export function serverName({
  name,
  ports,
}: {
  name: string
  ports: readonly number[]
}): string {
  return `${name} on ${portsText(ports)}`
}

export function programName({ servers }: ServerProgram): string {
  return serverName({
    name: servers[0].name,
    ports: servers.map(({ port }) => port),
  })
}

/** Which ports a stop ends: its own, and those that go with it. */
export function stopLabel(program: ServerProgram): string {
  const own = program.servers.map(({ port }) => port)
  const ports = [
    ...own,
    ...program.servers.flatMap((server) => server.also_ends ?? []),
  ]
  return new Set(ports).size > 1
    ? `Stop ${portsText(ports)}`
    : `Stop ${programName(program)}`
}

export function isOpenToNetwork({ servers }: ServerProgram): boolean {
  return servers.some(({ host }) => host === '0.0.0.0' || host === '::')
}

export function serversStillRun(count: number): string {
  return count === 1 ? '1 server still runs' : `${count} servers still run`
}
