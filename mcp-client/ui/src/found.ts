import { envRefsOf, free, type ImportResult, type ImportRow, LABELS, slugName } from './importer'

/** The answer of `mcp-client::found::list`: the servers in the agents' own config files, with no value that
 * could be a secret. A `""` in an entry is a place one of its `needs` names. */
export interface FoundServers {
  files: { agent: string; file: string; state: 'read' | 'absent' | 'unreadable' | 'timed_out' | 'invalid' }[]
  /** Project folders that were not looked into. */
  projects_skipped: number
  /** Servers left out of files that have too many. */
  servers_skipped: number
  servers: FoundServer[]
}

export interface FoundServer {
  name: string
  places: { agent: string; file: string; project?: string | null }[]
  entry: Record<string, unknown>
  target: string
  needs: { path: string; label: string; secret: boolean }[]
  left_out: { field: string; note?: string | null }[]
  notes: string[]
  skipped?: string | null
}

const PROBLEM: Partial<Record<FoundServers['files'][number]['state'], string>> = {
  unreadable: 'could not be read',
  timed_out: 'took too long, so servers in it may be missing',
  invalid: 'is not valid, so its servers are not listed',
}

/** The servers as rows to review. A person picks the ones to import, so the dialog starts with none. */
export function foundRows(found: FoundServers, existing: string[]): ImportResult {
  const used = new Set<string>()
  const rows = found.servers.map((server): ImportRow => {
    const name = free(slugName(server.name), '-', 24, (n) => used.has(n))
    used.add(name)
    const { entry } = server
    return {
      originalName: server.name || 'unnamed',
      name,
      status: server.skipped ? 'skipped' : existing.includes(name) ? 'replaces' : 'new',
      ...(server.skipped ? { skipReason: server.skipped } : {}),
      transport: server.skipped ? null : entry.type === 'stdio' ? 'stdio' : 'http',
      target: server.target,
      entry,
      secrets: [],
      needs: server.needs.map(({ path, label, secret }) => ({ path, label, password: secret, original: '' })),
      envRefs: envRefsOf(entry),
      // Two fields may go by the same name (`another field`): each is said once.
      ignored: [...new Map(server.left_out.map((left) => [left.field, left])).values()].map(({ field, note }) =>
        note ? { field, note } : { field },
      ),
      notes: [...new Set([...placesOf(server), ...server.notes])],
    }
  })
  return { source: 'found', sourceLabel: LABELS.found, rows }
}

/** Where a server is, one line per file: `Codex: ~/.codex/config.toml`. */
function placesOf({ places }: FoundServer): string[] {
  return places.map(({ agent, file, project }) => `${agent}: \`${file}\`${project ? ` for \`${project}\`` : ''}`)
}

/** What the person should know of the search itself, one line each. */
export function foundProblems(found: FoundServers): string[] {
  const problems = found.files.flatMap(({ file, state }) => (PROBLEM[state] ? [`\`${file}\` ${PROBLEM[state]}`] : []))
  const { projects_skipped: projects, servers_skipped: servers } = found
  if (projects > 0) {
    const folders = projects === 1 ? '1 project folder was' : `${projects} project folders were`
    problems.push(`${folders} not looked into. For a server missing here, choose its project's \`.mcp.json\` as a file`)
  }
  if (servers > 0) {
    const left = servers === 1 ? '1 server was' : `${servers} servers were`
    problems.push(`${left} left out: only the first 200 of a file are listed`)
  }
  return problems
}

/** Where it looked, for when nothing was found. */
export function lookedIn({ files }: FoundServers): string {
  return files.map(({ file }) => `\`${file}\``).join(', ')
}
