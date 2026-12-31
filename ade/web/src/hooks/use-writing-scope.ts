import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { MOST_BELOW, projectPlaces } from '@/hooks/use-repository-settings'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { isPlace } from '@/lib/repository-settings'

/**
 * Where a text for this repository belongs, from general to specific, for the
 * Writing settings: the project that has a checkout of it, then the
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
    // A service takes both spellings for one repository, the settings don't.
    return [
      ...(id && ids.size === 1 ? [`project:${id}`] : []),
      `repo:${scope.toLowerCase()}`,
    ]
  }
  const isMissing = isReal && (!caps.loaded || (caps.projects && !loaded))
  const known = scopeFrom(data)
  const isKnown =
    !isRepository ||
    (!isMissing &&
      !error &&
      // One that can't be read whole may be this repository's project.
      (!isAsked || (!!data && (known.length > 1 || !data.unread.length))))
  return {
    /** `null` until it is known: a project can still come. */
    scope: isKnown ? known : null,
    /**
     * Once it is known. It fails where it can't be: a project can name another
     * model, and the text would go to the wrong one.
     */
    readScope: async (): Promise<string[]> => {
      const unread = (what: string) =>
        new Error(
          `Nothing was sent to a model, because ${what} can't be read and may have Writing settings of its own. Try again.`,
        )
      if (isRepository && (isMissing || error))
        throw unread("this repository's project")
      if (!isAsked) return scopeFrom(undefined)
      const found = await queries.fetchQuery(places).catch(() => {
        throw unread("this repository's project")
      })
      const now = scopeFrom(found)
      if (now.length > 1) return now
      const crowded = found.unread.find(({ isCrowded }) => isCrowded)
      if (crowded)
        throw new Error(
          `Nothing was sent to a model, because ${crowded.folder} has more than ${MOST_BELOW} checkouts, too many to tell whether this repository belongs to that project. Add the repository's own folder to its project.`,
        )
      const [part] = found.unread
      if (part) throw unread(`the project in ${part.folder}`)
      return now
    },
  }
}
