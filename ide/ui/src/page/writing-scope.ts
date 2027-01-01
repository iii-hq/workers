/* Where a text written for this checkout belongs, for the router's `writing`
   settings that count only there: its chat project, then its repository, from
   general to specific. */

import type { Host } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { READ_ONLY } from './git'
import { git } from './git-actions'
import { isInside } from './worktrees'

interface Project {
  id: string
  folders: string[]
}

/** The project whose folder is the closest one around `path`, as the harness
    chooses it for a chat. */
export function projectAt(projects: readonly Project[], path: string): string | null {
  let best: { id: string; length: number } | null = null
  for (const { id, folders } of projects) {
    for (const folder of folders) {
      const around = folder === '/' || isInside(path, folder)
      if (around && (best === null || folder.length > best.length)) best = { id, length: folder.length }
    }
  }
  return best?.id ?? null
}

/** The same folder in the main checkout, for a worktree made elsewhere.
    `paths` is what `rev-parse` prints: the top of the checkout and its git
    dir, which for a worktree lies in the main one's `.git/worktrees`. */
export function inMainCheckout(root: string, paths: string): string | null {
  const [top, gitDir = ''] = paths.trim().split('\n')
  const main = /^(.+)\/\.git\/worktrees\/[^/]+$/.exec(gitDir)?.[1]
  if (!top || main === undefined) return null
  const below = isInside(root, top) ? root.slice(top.length) : ''
  return main + below
}

const TIMEOUT_MS = 5_000

/** A setting that may count can't be passed over in silence: it can name
    another model, and the text would go to the wrong one. */
const unread = (what: string, cause: string) =>
  new Error(`Nothing was sent to a model, because ${what} can't be read and may have settings of its own for texts. Try again. (${cause})`)

async function listProjects(host: Host): Promise<Project[]> {
  try {
    const listed = await host.iii.call<{ version?: number; projects: Project[] }>(
      'harness::projects::list',
      { version: 2 },
      { timeoutMs: TIMEOUT_MS },
    )
    // A harness from before projects answers with plain folders.
    return listed.version === 2 ? listed.projects : []
  } catch (error: unknown) {
    // Without a harness there are no projects.
    if (errorCode(error) === 'function_not_found') return []
    throw unread("this folder's project", errorMessage(error))
  }
}

async function projectScope(host: Host, root: string): Promise<string[]> {
  const projects = await listProjects(host)
  if (projects.length === 0) return []
  const own = projectAt(projects, root)
  if (own !== null) return [`project:${own}`]
  const what = "this folder's project"
  const paths = await git(host, root, [READ_ONLY, 'rev-parse', '--show-toplevel', '--absolute-git-dir'], TIMEOUT_MS).catch(
    (error: unknown) => {
      throw unread(what, errorMessage(error))
    },
  )
  if (paths.exit_code !== 0) throw unread(what, paths.timed_out ? 'git took too long' : `git ended with ${paths.exit_code}`)
  const main = inMainCheckout(root, paths.stdout)
  const id = main === null ? null : projectAt(projects, main)
  return id === null ? [] : [`project:${id}`]
}

async function repositoryScope(host: Host, root: string): Promise<string[]> {
  // The worker reads the remote's address: it can hold a password, and stays there.
  const { repository } = await host.iii
    .call<{ repository: string | null }>('shell::scm::repository', { path: root }, { timeoutMs: TIMEOUT_MS })
    .catch((error: unknown) => {
      throw unread("this folder's repository", errorMessage(error))
    })
  // Settings are found by the exact name, and hosts don't tell `Ada/App` from `ada/app`.
  return repository === null ? [] : [`repo:${repository.toLowerCase()}`]
}

/** Empty only where there is no project and no repository. When that can't be
    said, it fails with a sentence for the person. */
export async function writingScope(host: Host, root: string): Promise<string[]> {
  const found = await Promise.all([projectScope(host, root), repositoryScope(host, root)])
  return found.flat()
}
