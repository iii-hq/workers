/**
 * The repositories of the signed-in accounts, for the list under the field a
 * repository is typed into, and whether a service is ready at all.
 */
import { useEffect, useState } from 'react'
import {
  listRepositories,
  needsSignIn,
  type RepositoryInfo,
  type RepositorySource,
  searchRepositories,
} from '@/lib/backend/repositories'
import { errMsg } from '@/lib/working-dir'

export interface RepositoryList {
  readonly repositories: readonly RepositoryInfo[]
  readonly isPending: boolean
  readonly error: string | null
  readonly signIn: boolean
}

const NONE: RepositoryList = {
  repositories: [],
  isPending: false,
  error: null,
  signIn: false,
}
const PENDING: RepositoryList = { ...NONE, isPending: true }

/** Asked again after this long; signing in is asked about each time. */
const FRESH_MS = 60_000
const lists = new Map<string, { at: number; list: Promise<RepositoryList> }>()

function repositoryList(worker: string): Promise<RepositoryList> {
  const held = lists.get(worker)
  if (held && Date.now() - held.at < FRESH_MS) return held.list
  const list = listRepositories(worker).then(
    (repositories): RepositoryList => ({ ...NONE, repositories }),
    (error: unknown): RepositoryList => {
      lists.delete(worker)
      const message = errMsg(error)
      return { ...NONE, error: message, signIn: needsSignIn(message) }
    },
  )
  lists.set(worker, { at: Date.now(), list })
  return list
}

export function forgetRepositoryLists(): void {
  lists.clear()
}

/** By worker. Read as soon as the services are shown. */
export function useRepositoryLists(
  sources: readonly RepositorySource[],
): Readonly<Record<string, RepositoryList>> {
  const [read, setRead] = useState<Record<string, RepositoryList>>({})
  const workers = sources
    .filter((source) => source.canList)
    .map((source) => source.worker)
    .join('\n')
  useEffect(() => {
    let gone = false
    for (const worker of workers.split('\n').filter(Boolean)) {
      setRead((before) => ({ ...before, [worker]: before[worker] ?? PENDING }))
      void repositoryList(worker).then((list) => {
        if (!gone) setRead((before) => ({ ...before, [worker]: list }))
      })
    }
    return () => {
      gone = true
    }
  }, [workers])
  return read
}

const SEARCH_AFTER_MS = 300

/** What the service itself finds, once typing has paused. */
export function useRepositorySearch(
  source: RepositorySource | undefined,
  query: string,
): readonly RepositoryInfo[] {
  const worker = source?.canSearch ? source.worker : null
  const text = query.trim()
  const [found, setFound] = useState<{
    about: string
    repositories: readonly RepositoryInfo[]
  }>()
  const about = worker && text.length > 1 ? `${worker} ${text}` : null
  useEffect(() => {
    if (about === null || worker === null) return
    let gone = false
    const timer = window.setTimeout(() => {
      searchRepositories(worker, text).then(
        (repositories) => {
          if (!gone) setFound({ about, repositories })
        },
        // The list and the lookup are still there.
        () => undefined,
      )
    }, SEARCH_AFTER_MS)
    return () => {
      gone = true
      window.clearTimeout(timer)
    }
  }, [about, worker, text])
  return found && found.about === about ? found.repositories : NONE.repositories
}
