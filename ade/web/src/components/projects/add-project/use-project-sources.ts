/** The sources of `sources.ts`, with what the engine and its workers say. */
import { useEffect, useState } from 'react'
import type { ChatCapabilities } from '@/lib/chat-capabilities'
import { installableWorkers } from './installable-workers'
import {
  listProjectSources,
  type ProjectSource,
  servicesWithoutWorker,
} from './sources'
import { type RepositoryList, useRepositoryLists } from './use-repository-lists'

const NO_SOURCES: never[] = []
const NONE: ReadonlySet<string> = new Set()

/** Those of `names` that can be added; none until it is known. */
function useInstallableWorkers(names: readonly string[]): ReadonlySet<string> {
  const [found, setFound] = useState(NONE)
  const wanted = names.join('\n')
  useEffect(() => {
    if (wanted === '') return
    let gone = false
    void installableWorkers(wanted.split('\n')).then((installable) => {
      if (!gone) setFound(installable)
    })
    return () => {
      gone = true
    }
  }, [wanted])
  return found
}

export function useProjectSources(capabilities: ChatCapabilities): {
  sources: readonly ProjectSource[]
  lists: Readonly<Record<string, RepositoryList>>
} {
  const canClone = capabilities.cloneProjects && capabilities.cloneRepositories
  const lists = useRepositoryLists(
    canClone ? capabilities.repositorySources : NO_SOURCES,
  )
  const installable = useInstallableWorkers(
    canClone ? servicesWithoutWorker(capabilities) : NO_SOURCES,
  )
  return {
    sources: listProjectSources({ capabilities, lists, installable }),
    lists,
  }
}
