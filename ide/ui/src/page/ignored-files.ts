/* Files that are in no commit, above all those git ignores, such as `.env` or
   a local `CLAUDE.md`. git counts an ignored file as nobody's: a merge or a
   rebase that brings one of its name replaces it, without a word or a copy.
   `--no-overwrite-ignore` stops a switch and a fast-forward; the others are
   looked at here before they start. */

import type { Host } from '@iii-dev/console-ui'
import { READ_ONLY } from './git'
import { failure, git, literal, run, topOf } from './git-actions'
import { EMPTY_TREE } from './git-log'

/** So many paths are asked about at once: a command line has an end. */
const AT_ONCE = 1_000
const LONG_MS = 120_000
/** The paths a `git diff` or `git log` leaves with something in them. */
const NAMES = ['--no-ext-diff', '--no-renames', '--name-only', '--diff-filter=d', '-z']
/** A read of those. */
type Look = [typeof READ_ONLY, 'diff' | 'log', ...string[]]

/** Refuses a `git merge <from>` that would replace a file of no commit. */
export async function refuseMergeOverIgnored(host: Host, cwd: string, from: string): Promise<void> {
  const range = (await hasCommit(host, cwd)) ? await merged(host, cwd, [from], [`HEAD...${from}`]) : [EMPTY_TREE, from]
  await refuse(host, cwd, [[READ_ONLY, 'diff', ...NAMES, ...range]])
}

/** Refuses a `git revert` of `sha`: what it took out comes back. */
export async function refuseRevertOverIgnored(host: Host, cwd: string, sha: string, parent: string): Promise<void> {
  const range = await merged(host, cwd, [`--merge-base=${sha}`, parent], [sha, parent])
  await refuse(host, cwd, [[READ_ONLY, 'diff', ...NAMES, ...range]])
}

/** What `git diff` compares to see what a merge writes: `HEAD` and the finished
    merge, made without touching a file. Only that knows which folder a file goes
    to when one side renamed it. `otherwise` for a git too old for it. */
async function merged(host: Host, cwd: string, what: string[], otherwise: string[]): Promise<string[]> {
  const flags = ['--write-tree', '--name-only', '--no-messages', ...what.slice(0, -1)]
  const out = await git(host, cwd, ['merge-tree', ...flags, 'HEAD', ...what.slice(-1)], LONG_MS)
  if (out.exit_code === 129) return otherwise
  const [tree] = out.stdout.split('\n')
  // 1: it has conflicts, and the tree has those files too.
  const failed = out.exit_code === 1 && tree ? null : failure(out, 'git merge-tree')
  if (failed !== null) throw new Error(failed)
  return ['HEAD', tree]
}

/** The same for `git rebase <onto> [<branch>]`. `pulled` is the remote branch
    of a `git pull --rebase`, which looks in its past for where the two parted. */
export async function refuseRebaseOverIgnored(
  host: Host,
  cwd: string,
  onto: string,
  { branch = 'HEAD', pulled }: { branch?: string; pulled?: string } = {},
): Promise<void> {
  // Without a commit git refuses by itself.
  if (!(await hasCommit(host, cwd))) return
  const read = async (verb: 'rev-list' | 'rev-parse', ...args: string[]) =>
    (await run(host, cwd, [READ_ONLY, verb, ...args], `git ${verb}`)).stdout.trim()
  const fork = pulled ? await git(host, cwd, [READ_ONLY, 'merge-base', '--fork-point', pulled, branch]) : null
  const parted = fork?.exit_code === 0 ? [`^${fork.stdout.trim()}`] : []
  // Commits that stand on `onto` already stay as they are, one on the other, and
  // git checks out the last of them. All of them: nothing is replayed.
  let start = await read('rev-parse', `${onto}^{commit}`)
  const range = [branch, `^${onto}`, ...parted]
  // Any of these settings makes git begin at `onto` when a merge is among them.
  const own = ['--get-regexp', '^rebase\\.(updaterefs|rebasemerges|backend)$']
  const isPlain =
    (await git(host, cwd, [READ_ONLY, 'config', ...own])).exit_code !== 0 ||
    (await read('rev-list', '--count', '--merges', ...range)) === '0'
  const order = ['--reverse', '--topo-order', '--no-merges', '--parents']
  for (const line of isPlain ? (await read('rev-list', ...order, ...range)).split('\n') : []) {
    const [commit, parent] = line.split(' ')
    if (parent !== start) break
    start = commit
  }
  // The others are made anew: a file that one brings and a later one takes out
  // again is on disk in between.
  const anew = [...range, `^${start}`]
  await refuse(host, cwd, [
    [READ_ONLY, 'diff', ...NAMES, 'HEAD', start],
    [READ_ONLY, 'log', '--format=', '--no-show-signature', ...NAMES, ...anew],
  ])
}

const hasCommit = async (host: Host, cwd: string) =>
  (await git(host, cwd, [READ_ONLY, 'rev-parse', '--quiet', '--verify', 'HEAD'])).exit_code === 0

/** Refuses when a path one of `looks` names is a file here that is in no
    commit, or lies below one, or is a folder with such files. */
async function refuse(host: Host, cwd: string, looks: readonly Look[]): Promise<void> {
  const top = await topOf(host, cwd)
  const brought = new Set<string>()
  for (const look of looks) {
    const out = await run(host, top, [...look, '--'], `git ${look[1]}`)
    if (out.stdout_truncated) {
      throw new Error('too many files change to see whether one that is in no commit is replaced: use a terminal')
    }
    for (const path of out.stdout.split('\0')) if (path !== '') brought.add(path)
  }
  const folders = new Set<string>()
  for (const path of brought) {
    for (let end = path.lastIndexOf('/'); end > 0; end = path.lastIndexOf('/', end - 1)) folders.add(path.slice(0, end))
  }
  const lost = new Set([
    ...(await untracked(host, top, [...brought])),
    // Once more by git's own rule, which alone looks into a repository that
    // lies in an ignored folder.
    ...(await untracked(host, top, [...brought], '--ignored', '--exclude-standard')),
    // A file, or a link, where a folder comes. Whole folders end in a slash.
    ...(await untracked(host, top, [...folders], '--directory')).filter((path) => folders.has(path)),
  ])
  if (lost.size === 0) return
  const it = lost.size === 1 ? 'it' : 'them'
  throw new Error(
    `git would replace ${someOf([...lost])} without a copy, and no commit has ${it}: move ${it} elsewhere first`,
  )
}

async function untracked(host: Host, top: string, paths: readonly string[], ...flags: string[]): Promise<string[]> {
  if (paths.length > AT_ONCE) return halves(host, top, paths, flags)
  if (paths.length === 0) return []
  const args = ['-z', '--others', ...flags, '--', ...literal(paths)]
  const out = await run(host, top, [READ_ONLY, 'ls-files', ...args], 'git ls-files')
  // One path with more than fits is a folder, and a few of its files will do.
  if (out.stdout_truncated && paths.length > 1) return halves(host, top, paths, flags)
  return out.stdout.split('\0').slice(0, -1)
}

async function halves(host: Host, top: string, paths: readonly string[], flags: string[]): Promise<string[]> {
  const half = Math.ceil(paths.length / 2)
  return [
    ...(await untracked(host, top, paths.slice(0, half), ...flags)),
    ...(await untracked(host, top, paths.slice(half), ...flags)),
  ]
}

/** Up to three of `files`, or the first and how many more. */
export const someOf = (files: readonly string[]) =>
  files.length > 3 ? `${files[0]} and ${files.length - 1} more files` : files.join(', ')
