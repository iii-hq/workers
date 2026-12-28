import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { projectPlaces } from '@/hooks/use-repository-settings'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { isPlace } from '@/lib/repository-settings'

/**
 * Where a text for this repository belongs, from general to specific, for the
 * `writing` worker's settings: the project that has a checkout of it, then the
 * repository. With two such projects neither counts.
 */
export function useWritingScope(
  host: string,
  scope: string,
  /** Whether there is somebody who writes: before that no folder is read. */
  isWanted: boolean,
) {
  const isReal = getDefaultBackend().id === 'real'
  const caps = useChatCapabilities(isReal && isWanted)
  const { projects, loaded, error } = useChatProjects(isReal && isWanted)
  const queries = useQueryClient()
  // A project in Jira has no checkout, so nothing leads from it to one here.
  const isRepository = scope.includes('/')
  const places = projectPlaces(projects)
  const isAsked = isRepository && projects.length > 0
  const { data } = useQuery({ ...places, enabled: isWanted && isAsked })

  const scopeFrom = (found: typeof data): string[] => {
    if (!isRepository) return []
    const ids = new Set(
      found?.places
        .filter(({ places }) =>
          places.some((place) => isPlace(place, { host, scope })),
        )
        .map(({ id }) => id),
    )
    const [id] = ids
    return [...(id && ids.size === 1 ? [`project:${id}`] : []), `repo:${scope}`]
  }
  return {
    /** As far as it is known: a project can still come. */
    scope: scopeFrom(data),
    /**
     * Once it is known. It fails where it can't be: a project can name another
     * model, and the text would go to the wrong one.
     */
    readScope: async (): Promise<string[]> => {
      const unread = (what: string) =>
        new Error(
          `Nothing was sent to a model, because ${what} can't be read and may have Writing settings of its own. Try again.`,
        )
      const isMissing = isReal && (!caps.loaded || (caps.projects && !loaded))
      if (isRepository && (isMissing || error))
        throw unread("this repository's project")
      if (!isAsked) return scopeFrom(undefined)
      const found = await queries.fetchQuery(places).catch(() => {
        throw unread("this repository's project")
      })
      const now = scopeFrom(found)
      const [folder] = found.unread
      if (folder && now.length < 2) throw unread(`the project in ${folder}`)
      return now
    },
  }
}
