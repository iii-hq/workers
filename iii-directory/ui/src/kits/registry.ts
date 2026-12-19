/** Fields consumed from directory::registry::kits::{list,info}. */
export interface RegistryKit {
  id: string
  author: { handle: string; name: string | null; verified: boolean }
  version: string
  description: string | null
  tags: string[]
  counts: { agents: number; skills: number; workers: number }
}

export interface RegistryPage {
  kits: RegistryKit[]
  pagination: { next_cursor: string | null; has_more: boolean; page_size: number }
}

export interface RegistryInfo {
  kit: RegistryKit & {
    license: string | null
    agents: { id: string; name: string | null; description: string | null }[]
    skills: { id: string; title: string | null; description: string | null }[]
    workers: { name: string; range: string; resolved: string | null; description: string | null }[]
  }
  versions: { version: string }[]
}

/** In-memory navigation snapshot. A cursor belongs only to this exact query. */
export interface Origin {
  query: string
  page?: RegistryPage
  detail?: { id: string; version?: string }
  focus?: string
}

export function resultsLabel(query: string) {
  return query.trim() ? `Results for “${query.trim()}”` : 'All kits'
}
