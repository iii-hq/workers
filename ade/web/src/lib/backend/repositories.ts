/**
 * Repositories of the services the engine has a worker for. Such a worker is
 * known by what it can do: `<worker>::repo::view` looks one up,
 * `<worker>::repo::list` lists the account's, `<worker>::search::repos` finds
 * others. Their answers differ, so what the console needs is read from the
 * names they are known to use.
 */
import { getIiiClient } from '@/lib/iii-client'

const VIEW_SUFFIX = '::repo::view'
const LIST_SUFFIX = '::repo::list'
const SEARCH_SUFFIX = '::search::repos'

export interface RepositorySource {
  /** The worker's name: `github`. */
  worker: string
  canList: boolean
  canSearch: boolean
}

export interface RepositoryInfo {
  nameWithOwner: string
  /** Its page, which is an address to clone from too. */
  url: string
  description?: string
  /** For "newest first"; 0 when the service doesn't say. */
  changedAt: number
}

/** The services in the engine's catalogue, by name. */
export function repositorySourcesIn(
  ids: ReadonlySet<string>,
): RepositorySource[] {
  return [...ids]
    .filter((id) => id.endsWith(VIEW_SUFFIX))
    .map((id) => id.slice(0, -VIEW_SUFFIX.length))
    .filter((worker) => worker.length > 0 && !worker.includes('::'))
    .sort()
    .map((worker) => ({
      worker,
      canList: ids.has(`${worker}${LIST_SUFFIX}`),
      canSearch: ids.has(`${worker}${SEARCH_SUFFIX}`),
    }))
}

function text(record: Record<string, unknown>, keys: string[]) {
  for (const key of keys) {
    const value = record[key]
    if (typeof value === 'string' && value.length > 0) return value
  }
  return undefined
}

function parseRepository(raw: unknown): RepositoryInfo | null {
  if (!raw || typeof raw !== 'object') return null
  const record = raw as Record<string, unknown>
  const nameWithOwner = text(record, [
    'nameWithOwner',
    'fullName',
    'full_name',
    'path_with_namespace',
  ])
  const url = text(record, ['url', 'web_url', 'html_url'])
  if (!nameWithOwner || !url || !/^https:\/\//i.test(url) || !URL.canParse(url))
    return null
  const changed = Date.parse(
    text(record, [
      'pushedAt',
      'last_activity_at',
      'updatedAt',
      'pushed_at',
      'updated_at',
    ]) ?? '',
  )
  return {
    nameWithOwner,
    url,
    description: text(record, ['description']),
    changedAt: Number.isFinite(changed) ? changed : 0,
  }
}

/** What an answer is about, without the envelope some workers put around it. */
function inside(raw: unknown): unknown {
  const value = (raw as { value?: unknown } | null)?.value
  return value === undefined ? raw : value
}

function parseRepositories(raw: unknown): RepositoryInfo[] {
  const value = inside(raw)
  const rows = Array.isArray(value)
    ? value
    : value && typeof value === 'object'
      ? (Object.values(value).find(Array.isArray) ?? [])
      : []
  return rows
    .flatMap((row: unknown) => parseRepository(row) ?? [])
    .sort((a, b) => b.changedAt - a.changedAt)
}

export async function viewRepository(
  worker: string,
  name: string,
): Promise<RepositoryInfo> {
  const client = await getIiiClient()
  // Each worker reads the one it knows.
  const repository = parseRepository(
    inside(
      await client.call(`${worker}${VIEW_SUFFIX}`, {
        repo: name,
        project: name,
      }),
    ),
  )
  if (!repository) throw new Error('The answer names no repository.')
  return repository
}

/** The account's repositories, newest first. */
export async function listRepositories(
  worker: string,
): Promise<RepositoryInfo[]> {
  const client = await getIiiClient()
  return parseRepositories(
    await client.call(`${worker}${LIST_SUFFIX}`, {
      limit: 100,
      per_page: 100,
    }),
  )
}

export async function searchRepositories(
  worker: string,
  query: string,
): Promise<RepositoryInfo[]> {
  const client = await getIiiClient()
  return parseRepositories(
    await client.call(`${worker}${SEARCH_SUFFIX}`, { query, limit: 20 }),
  )
}

/** The worker is there, but nobody has signed in to the service with it. */
export function needsSignIn(message: string): boolean {
  return /auth(?:entication)?\b.*(?:login|required|failed)|not (?:logged|signed) in|sign in|bad credentials|unauthori[sz]ed|\b401\b|GH_TOKEN/i.test(
    message,
  )
}
