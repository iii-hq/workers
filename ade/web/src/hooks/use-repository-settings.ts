import { useQuery } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import {
  MERGE_METHODS,
  ownSettings,
  type RepositorySettings,
  repositorySettings,
} from '@/lib/repository-settings'

/** So long a merge waits for what is set, then it goes on without. */
const PATIENCE_MS = 5_000

async function readSettings(host: string, repository: string) {
  const client = await getIiiClient()
  const { merge_method, remove_agent_credits } =
    await client.call<RepositorySettings>(
      'harness::repositories::settings',
      { host, repository },
      { timeoutMs: PATIENCE_MS },
    )
  if (
    typeof remove_agent_credits !== 'boolean' ||
    (merge_method !== null && !MERGE_METHODS.includes(merge_method))
  )
    throw new Error('The harness returned invalid repository settings.')
  return { merge_method, remove_agent_credits }
}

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

/** The harness resolves project overrides for the page and the merge workers. */
export function useRepositorySettings(
  host: string,
  scope: string,
): RepositoryChoice {
  const isReal = getDefaultBackend().id === 'real'
  const caps = useChatCapabilities(isReal)
  const { settings } = useChatSettings(isReal)
  const { projects, loaded, error, revision } = useChatProjects(isReal)
  const all = repositorySettings(settings)
  const ask =
    isReal &&
    caps.loaded &&
    loaded &&
    all !== null &&
    projects.some((project) => Object.keys(ownSettings(project)).length > 0)
  const { data, isPending, isError } = useQuery({
    // The project revision changes on every edit, including folders and overrides.
    queryKey: ['repository-settings', host, scope, revision, all],
    queryFn: () => readSettings(host, scope),
    enabled: ask,
    staleTime: 5 * 60_000,
    retry: false,
  })
  const isUnread =
    isReal &&
    (!caps.loaded ||
      (caps.chatSettings && !settings) ||
      (all !== null && caps.projects && !loaded) ||
      (ask && isPending))
  const isTooLong = useIsTooLong(isUnread)
  const unknownProjects = isReal && all !== null && !!error
  return {
    settings: ask && !isError && data ? data : all,
    isReading: isUnread && !isTooLong,
    isUnsure: isTooLong || (ask ? isError : unknownProjects),
  }
}
