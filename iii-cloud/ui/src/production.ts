// What production has of a work that went live, as the machine knows it (D-346): it compares the folder's commits with
// the ones each environment runs, a squash of GitHub's included.
import type { Host } from '@iii-dev/console-ui'
import { useEffect, useState } from 'react'
import { sameCommit } from './commits'

type LinkedEnvironment = {
  id: string
  name: string
  production: boolean
  url: string | null
  /** `made`: which of the commits made on this machine production runs, and which it doesn't. */
  current: {
    id: string
    number: number
    sha: string | null
    made?: { live: string[]; not_live: string[] } | null
  } | null
}
export type LinkedProject = { id: string; team_id: string; environments: LinkedEnvironment[] }

const READ_EVERY = 30_000

/** The project of an environment, with what each of its environments runs. Null until the machine answers. */
export function useLinkedProject(host: Host, folder: string | null | undefined, envId: string, at: unknown) {
  const [read, setRead] = useState<LinkedProject | null>(null)
  // `at`: there is something new to read.
  useEffect(() => {
    if (!folder) return
    let on = true
    const ask = () =>
      host.iii
        .call<{ folders?: { projects: LinkedProject[] }[] } | null>('iii-cloud::project::status', { folders: [folder] })
        .then((answer) => {
          const projects = answer?.folders?.flatMap((f) => f.projects) ?? []
          if (on) setRead(projects.find((p) => p.environments.some((e) => e.id === envId)) ?? null)
        })
        // An older worker, or no answer: nothing is said of production.
        .catch(() => undefined)
    // Production is also made and deployed from iii cloud, and nothing of it is pushed here (D-368).
    const again = () => {
      if (document.visibilityState === 'visible') void ask()
    }
    void ask()
    const every = setInterval(again, READ_EVERY)
    document.addEventListener('visibilitychange', again)
    return () => {
      on = false
      clearInterval(every)
      document.removeEventListener('visibilitychange', again)
    }
  }, [host, folder, envId, at])
  return read?.environments.some((e) => e.id === envId) ? read : null
}

/** Whether production has any of `shas`, the names a work's commit goes by. Null: the machine can't tell. */
export function inProduction(
  p: LinkedProject,
  shas: readonly (string | null | undefined)[],
): 'has' | 'lacks' | 'none' | null {
  const production = p.environments.find((e) => e.production)
  if (!production) return 'none'
  const { current } = production
  if (!current) return 'lacks'
  const among = (list: readonly (string | null)[] = []) =>
    list.some((x) => shas.some((sha) => x && sha && sameCommit(x, sha)))
  if (among([current.sha]) || among(current.made?.live)) return 'has'
  return among(current.made?.not_live) ? 'lacks' : null
}
