import { useQuery } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { getDefaultBackend } from '@/lib/backend'
import type { ChatProject } from '@/lib/backend/projects'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { errText } from '@/lib/errors'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import {
  isPlace,
  ownSettings,
  type Remote,
  type RemotePlace,
  type RepositorySettings,
  remotePlace,
  repositorySettings,
} from '@/lib/repository-settings'

/** A slow disk doesn't hold up a merge for long. */
const TIMEOUT_MS = 4_000
/** The `ide` worker gives git 4 seconds. */
const REMOTES_MS = 5_000
/** Repositories looked for below a folder that is none itself. */
const MOST_BELOW = 40

/** What a command printed, or `null` when it failed. */
async function printed(
  client: IiiClient,
  cwd: string,
  command: string,
  args: string[],
): Promise<string | null> {
  try {
    const { exit_code, stdout } = await client.call<{
      exit_code: number | null
      stdout: string
    }>('shell::exec', { command, args, cwd, timeout_ms: TIMEOUT_MS })
    return exit_code === 0 ? stdout : null
  } catch (error) {
    // The shell has looked: the folder is gone, or it may not go there.
    if (/\bS21\d\b/.test(errText(error))) return null
    throw error
  }
}

/**
 * Where the remotes of a folder lead: nowhere also without a repository. An
 * `ide` worker that doesn't tell all of them tells `origin`. Fails when git
 * can't say.
 */
async function remotesIn(
  client: IiiClient,
  path: string,
): Promise<RemotePlace[]> {
  try {
    const { repository, host, remotes } = await client.call<{
      repository: string | null
      host: string | null
      remotes?: Remote[]
    }>('shell::scm::repository', { path }, { timeoutMs: REMOTES_MS })
    const origin = repository && host ? [{ repository, host }] : []
    return (remotes ?? origin).map(remotePlace)
  } catch (error) {
    // Gone or closed, which it doesn't tell apart: a command there does.
    if (/\bS211\b/.test(errText(error))) return []
    throw error
  }
}

/** Where the remotes of a folder lead, or those of the checkouts in it. */
async function placesIn(
  client: IiiClient,
  folder: string,
): Promise<RemotePlace[]> {
  const own = await remotesIn(client, folder)
  if (own.length > 0) return own
  const below = await printed(client, folder, 'find', [
    '.',
    '-maxdepth',
    '3',
    '(',
    '-name',
    'node_modules',
    '-prune',
    ')',
    '-o',
    '-name',
    '.git',
    '-prune',
    '-print',
  ])
  const found = (below ?? '').split('\n').filter(Boolean)
  // It is a repository itself whose remotes lead nowhere: what is in it, such as
  // a submodule, isn't the project's.
  if (found.includes('./.git')) return []
  const checkouts = found
    .slice(0, MOST_BELOW)
    .map(
      (path) =>
        `${folder}/${path.replace(/^\.\//, '').replace(/\/?\.git$/, '')}`,
    )
  const each = await Promise.allSettled(
    checkouts.map((path) => remotesIn(client, path)),
  )
  return each.flatMap((one) => (one.status === 'fulfilled' ? one.value : []))
}

interface Found {
  places: { id: string; places: RemotePlace[] }[]
  /** Some folders couldn't be read. */
  isPart: boolean
}

async function placesOf(projects: readonly ChatProject[]): Promise<Found> {
  const client = await getIiiClient()
  const folders = projects.flatMap(({ id, folders }) =>
    folders.map((folder) => ({ id, folder })),
  )
  const read = await Promise.allSettled(
    folders.map(({ folder }) => placesIn(client, folder)),
  )
  // One folder can be gone. When none could be read, nobody runs commands
  // here right now, and that is no answer to keep.
  const [first] = read
  if (
    first?.status === 'rejected' &&
    read.every((one) => one.status === 'rejected')
  )
    throw first.reason
  return {
    places: read.flatMap((one, index) =>
      one.status === 'fulfilled'
        ? [{ id: folders[index].id, places: one.value }]
        : [],
    ),
    isPart: read.some((one) => one.status === 'rejected'),
  }
}

/** So long a merge waits for what is set, then it goes on without. */
const PATIENCE_MS = 5_000

/** Whether something has lasted longer than anybody should wait for it. */
function useIsTooLong(lasts: boolean): boolean {
  const [isTooLong, setTooLong] = useState(false)
  useEffect(() => {
    if (!lasts) return
    const timer = setTimeout(() => setTooLong(true), PATIENCE_MS)
    return () => {
      clearTimeout(timer)
      setTooLong(false)
    }
  }, [lasts])
  return lasts && isTooLong
}

export interface RepositoryChoice {
  /** `null` on a harness that has no such settings, and while it isn't known. */
  settings: RepositorySettings | null
  /** It may still become another one: for some seconds, never for good. */
  isReading: boolean
  /** It couldn't be read, or not whether a project has a choice of its own. */
  isUnsure: boolean
}

/**
 * What a merge in this repository starts with: the choice of the project that
 * has a checkout of it, else the one for all; also when two projects have one
 * and don't agree.
 */
export function useRepositorySettings(
  host: string,
  scope: string,
): RepositoryChoice {
  const isReal = getDefaultBackend().id === 'real'
  const caps = useChatCapabilities(isReal)
  const { settings } = useChatSettings(isReal)
  const { projects, loaded } = useChatProjects(isReal)
  const all = repositorySettings(settings)
  // Nobody looks into a folder as long as every project follows the setting.
  const own = projects.filter(
    (project) => Object.keys(ownSettings(project)).length > 0,
  )
  const { data, isPending, isError } = useQuery({
    queryKey: ['project-places', own.map(({ id, folders }) => [id, folders])],
    queryFn: () => placesOf(own),
    enabled: all !== null && own.length > 0,
    staleTime: ({ state }) => (state.data?.isPart ? 30_000 : 5 * 60_000),
    retry: false,
  })
  const isUnread =
    isReal &&
    (!caps.loaded ||
      (caps.chatSettings && !settings) ||
      (all !== null && caps.projects && !loaded) ||
      (all !== null && own.length > 0 && isPending))
  const isTooLong = useIsTooLong(isUnread)

  const ids = new Set(
    data?.places
      .filter(({ places }) =>
        places.some((place) => isPlace(place, { host, scope })),
      )
      .map(({ id }) => id),
  )
  const choices = own.filter(({ id }) => ids.has(id)).map(ownSettings)
  const agreed = Object.fromEntries(
    Object.entries(choices[0] ?? {}).filter(([name, value]) =>
      choices.every((one) => one[name as keyof typeof one] === value),
    ),
  )
  return {
    settings: all && { ...all, ...agreed },
    isReading: isUnread && !isTooLong,
    isUnsure:
      isTooLong ||
      (own.length > 0 && ids.size === 0 && (isError || data?.isPart === true)),
  }
}
