/* Where a text written for this checkout belongs, for the settings of the
   `writing` worker that count only there: its chat project, then its
   repository, from general to specific. */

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

/** `owner/name` of a remote's address, with every group for GitLab. Nothing
    else of it: an address can hold a password. Null for a local folder. */
export function repositoryOf(address: string): string | null {
  const url = /^(?:https?|ssh|git):\/\/[^/]+\/(.+)$/i.exec(address)
  const short = /^(?:[^/:@]+@)?[^/:@]{2,}:(?!\/\/|\\)(.+)$/.exec(address)
  const path = (url ?? short)?.[1].replace(/^\/+|\/+$/g, '').replace(/\.git$/, '')
  return path !== undefined && /^[\w.~-]+(?:\/[\w.~-]+)+$/.test(path) ? path : null
}

/** The same folder in the main checkout, for a worktree made elsewhere.
    `paths` is what `rev-parse` prints: the top of the checkout, its git dir
    and the common one. Git before 2.31 prints no absolute common dir. */
export function inMainCheckout(root: string, paths: string): string | null {
  const [top, gitDir, commonDir] = paths.trim().split('\n')
  if (!top || !commonDir?.startsWith('/') || commonDir === gitDir || !commonDir.endsWith('/.git')) return null
  const below = isInside(root, top) ? root.slice(top.length) : ''
  return commonDir.slice(0, -'/.git'.length) + below
}

const TIMEOUT_MS = 5_000

/** A setting that may count can't be passed over in silence: it can name
    another model, and the text would go to the wrong one. */
const unread = (what: string, cause: string) =>
  new Error(`Nothing was sent to a model, because ${what} can't be read and may have Writing settings of its own. Try again. (${cause})`)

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
  const paths = await read(host, root, "this folder's project", [
    'rev-parse',
    '--show-toplevel',
    '--absolute-git-dir',
    '--path-format=absolute',
    '--git-common-dir',
  ])
  const main = inMainCheckout(root, paths.stdout)
  const id = main === null ? null : projectAt(projects, main)
  return id === null ? [] : [`project:${id}`]
}

async function repositoryScope(host: Host, root: string): Promise<string[]> {
  // It ends with 1 when there is no such remote.
  const out = await read(host, root, "this folder's repository", ['config', '--get', 'remote.origin.url'], [0, 1])
  const repository = repositoryOf(out.stdout.trim())
  return repository === null ? [] : [`repo:${repository}`]
}

async function read(host: Host, root: string, what: string, args: string[], fine: readonly number[] = [0]) {
  const out = await git(host, root, [READ_ONLY, ...args], TIMEOUT_MS).catch((error: unknown) => {
    throw unread(what, errorMessage(error))
  })
  if (out.exit_code === null || !fine.includes(out.exit_code)) {
    throw unread(what, out.timed_out ? 'git took too long' : `git ended with ${out.exit_code}`)
  }
  return out
}

/** Empty only where there is no project and no repository. When that can't be
    said, it fails with a sentence for the person. */
export async function writingScope(host: Host, root: string): Promise<string[]> {
  const found = await Promise.all([projectScope(host, root), repositoryScope(host, root)])
  return found.flat()
}
