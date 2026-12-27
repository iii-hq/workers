/* Where a text written for this checkout belongs, for the settings of the
   `writing` worker that count only there: its chat project, then its
   repository, from general to specific. */

import type { Host } from '@iii-dev/console-ui'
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

async function projectScope(host: Host, root: string): Promise<string[]> {
  const [listed, paths] = await Promise.all([
    host.iii.call<{ version?: number; projects: Project[] }>(
      'harness::projects::list',
      { version: 2 },
      { timeoutMs: TIMEOUT_MS },
    ),
    git(
      host,
      root,
      [READ_ONLY, 'rev-parse', '--show-toplevel', '--absolute-git-dir', '--path-format=absolute', '--git-common-dir'],
      TIMEOUT_MS,
    ),
  ])
  // A harness from before projects answers with plain folders.
  if (listed.version !== 2) return []
  const main = paths.exit_code === 0 ? inMainCheckout(root, paths.stdout) : null
  const id = projectAt(listed.projects, root) ?? (main === null ? null : projectAt(listed.projects, main))
  return id === null ? [] : [`project:${id}`]
}

async function repositoryScope(host: Host, root: string): Promise<string[]> {
  const out = await git(host, root, [READ_ONLY, 'remote', 'get-url', 'origin'], TIMEOUT_MS)
  const repository = out.exit_code === 0 ? repositoryOf(out.stdout.trim()) : null
  return repository === null ? [] : [`repo:${repository}`]
}

/** What can't be read is left out: the text is then written by the more
    general settings, as without a project. */
export async function writingScope(host: Host, root: string): Promise<string[]> {
  const nothing = (): string[] => []
  const found = await Promise.all([
    projectScope(host, root).catch(nothing),
    repositoryScope(host, root).catch(nothing),
  ])
  return found.flat()
}
