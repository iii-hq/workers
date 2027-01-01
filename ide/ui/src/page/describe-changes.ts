/* What Generate tells a model about changed files: their diff, and only the
   name of a file the IDE keeps protected, such as `.env`. */

import type { Host } from '@iii-dev/console-ui'
import { coderInfo } from './coder'
import { type GitComparisonEntry, READ_ONLY } from './git'
import { git } from './git-actions'
import { gitDescribeChanges } from './git-log'
import { isProtectedPath } from './protected-paths'

export type Entry = Pick<GitComparisonEntry, 'path' | 'status' | 'renameFrom'>

/** The top of the checkout and the folder itself, as git names them: without
    links on the way, like the worker's base paths. */
export async function whereIs(host: Host, root: string): Promise<{ top: string; here: string }> {
  const out = await git(host, root, [READ_ONLY, 'rev-parse', '--show-toplevel', '--show-prefix'])
  const [top, below = ''] = out.stdout.split('\n')
  if (out.exit_code !== 0 || !top) throw new Error("The changes can't be read right now.")
  return { top, here: below === '' ? top : `${top}/${below.replace(/\/$/, '')}` }
}

export async function describeChanges(
  host: Host,
  root: string,
  entries: readonly Entry[],
  budget?: number,
): Promise<string> {
  const [info, { here }] = await Promise.all([coderInfo(host), whereIs(host, root)])
  const globs = info.non_accessible_globs
  // An empty list protects nothing; without one nobody knows what it protects.
  if (!Array.isArray(globs)) {
    throw new Error("The ide worker doesn't say which files are protected, so nothing was sent to a model. Update the worker.")
  }
  // Base paths can lie in one another: a match from any of them counts, and
  // one from the whole path too.
  const bases = [[], ...info.base_paths.map((base) => [base])]
  const isProtected = (path: string) => bases.some((base) => isProtectedPath(path, globs, here, base))
  const open = entries.filter(({ path, renameFrom }) => !isProtected(path) && !(renameFrom && isProtected(renameFrom)))
  const hidden = entries.filter((entry) => !open.includes(entry))
  // Git shows the old name as a deleted file where it can't pair the two.
  const without = hidden.flatMap(({ path, renameFrom }) => (renameFrom ? [path, renameFrom] : [path]))
  const shown = open.length === 0 ? '' : await gitDescribeChanges(host, root, open, budget, without)
  const list = hidden.map(({ path }) => `- ${path}\n`).join('')
  const names = hidden.length === 0 ? '' : `\n\nChanged too, but not shown here:\n${list}`
  const text = `${shown}${names}`.trim()
  // Such as an edit that was staged and then taken back.
  if (text === '') throw new Error('There are no changes to write about.')
  return text
}
