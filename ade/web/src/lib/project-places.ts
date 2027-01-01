import { errorCode } from '@iii-dev/console-ui/format'
import { queryOptions } from '@tanstack/react-query'
import type { ChatProject } from '@/lib/backend/projects'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'

/** The worker gives up after 4 seconds itself. */
const TIMEOUT_MS = 5_000

/** A remote as the `ide` worker tells it: never its address. */
interface Remote {
  repository: string
  host: string
}

/** Where a remote leads. */
interface RemotePlace {
  /** `null`: a name of the person's own, from their SSH configuration. */
  host: string | null
  path: string
}

/** Any port, and the other door GitHub has for SSH, are the same service. */
const hostName = (host: string) =>
  host
    .toLowerCase()
    .replace(/:\d+$/, '')
    .replace(/^ssh\.(github\.com)$/, '$1')

const remotePlace = ({ repository, host }: Remote): RemotePlace => ({
  host: host.includes('.') ? hostName(host) : null,
  path: repository.toLowerCase(),
})

export const isPlace = (
  { host, path }: RemotePlace,
  of: { host: string; scope: string },
) =>
  path === of.scope.toLowerCase() &&
  (host === null || host === hostName(of.host))

interface FolderPlaces {
  places: RemotePlace[]
  /** Not every checkout below it was read. */
  isPart: boolean
}

/** Where the remotes of a folder lead, or those of the checkouts in it. */
async function placesIn(
  client: IiiClient,
  folder: string,
): Promise<FolderPlaces> {
  const told = await client
    .call<{
      repository: string | null
      host: string | null
      remotes?: Remote[]
      below?: { remotes: Remote[]; more: boolean }
    }>(
      'shell::scm::repository',
      { path: folder, below: true },
      { timeoutMs: TIMEOUT_MS },
    )
    .catch((error: unknown) => {
      if (errorCode(error) === 'FOLDER_GONE') return null
      throw error
    })
  if (!told) return { places: [], isPart: false }
  const { repository, host, below } = told
  const origin = repository && host ? [{ repository, host }] : []
  const own = told.remotes ?? origin
  if (own.length > 0) return { places: own.map(remotePlace), isPart: false }
  return {
    places: (below?.remotes ?? []).map(remotePlace),
    // An older `ide` worker doesn't look below.
    isPart: below?.more ?? true,
  }
}

interface Found {
  places: { id: string; places: RemotePlace[] }[]
  /** The folders that couldn't be read, or not whole. */
  unread: { folder: string; isPart: boolean }[]
}

async function placesOf(projects: readonly ChatProject[]): Promise<Found> {
  const client = await getIiiClient()
  const folders = projects.flatMap(({ id, folders }) =>
    folders.map((folder) => ({ id, folder })),
  )
  const read = await Promise.allSettled(
    folders.map(({ folder }) => placesIn(client, folder)),
  )
  // When none could be read, nobody looks into folders here right now, and that
  // is no answer to keep.
  const [first] = read
  if (
    first?.status === 'rejected' &&
    read.every((one) => one.status === 'rejected')
  )
    throw first.reason
  const found: Found = { places: [], unread: [] }
  for (const [index, one] of read.entries()) {
    const { id, folder } = folders[index]
    if (one.status === 'rejected') {
      found.unread.push({ folder, isPart: false })
      continue
    }
    found.places.push({ id, places: one.value.places })
    if (one.value.isPart) found.unread.push({ folder, isPart: true })
  }
  return found
}

/** Where the checkouts of these projects come from. */
export const projectPlaces = (projects: readonly ChatProject[]) =>
  queryOptions({
    queryKey: [
      'project-places',
      projects.map(({ id, folders }) => [id, folders]),
    ],
    queryFn: () => placesOf(projects),
    staleTime: ({ state }) => (state.data?.unread.length ? 30_000 : 5 * 60_000),
    retry: false,
  })
