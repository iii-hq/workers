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
type Look = [typeof READ_ONLY, 'diff' | 'log' | 'ls-tree', ...string[]]

/** Refuses a `git merge <from>` that would replace a file of no commit. */
export async function refuseMergeOverIgnored(host: Host, cwd: string, from: string): Promise<void> {
  const range = (await hasCommit(host, cwd)) ? await merged(host, cwd, from) : [EMPTY_TREE, from]
  await refuse(host, cwd, [[READ_ONLY, 'diff', ...NAMES, ...range]])
}

/** Refuses a `git revert` of `sha`: what it took out comes back. */
export async function refuseRevertOverIgnored(host: Host, cwd: string, sha: string, parent: string): Promise<void> {
  await refuse(host, cwd, [[READ_ONLY, 'diff', ...NAMES, ...(await merged(host, cwd, parent, sha))]])
}

/** What `git diff` compares to see what a merge writes: `HEAD` and the finished
    merge of `from`, made without touching a file. Only that knows which folder a
    file goes to when one side renamed it. `base`, where the two parted, is git's
    to find unless it is given. */
async function merged(host: Host, cwd: string, from: string, base?: string): Promise<string[]> {
  const flags = ['--write-tree', '--name-only', '--no-messages', ...(base ? [`--merge-base=${base}`] : [])]
  const out = await git(host, cwd, ['merge-tree', ...flags, 'HEAD', from], LONG_MS)
  // Before git 2.38, and 2.40 for a revert.
  if (out.exit_code === 129) return unmerged(host, cwd, from, base)
  const [tree] = out.stdout.split('\n')
  // 1: it has conflicts, and the tree has those files too.
  const failed = out.exit_code === 1 && tree ? null : failure(out, 'git merge-tree')
  if (failed !== null) throw new Error(failed)
  return ['HEAD', tree]
}

const BEYOND = "and this git can't say where its files go: use a terminal, or git 2.40"

/** The same with an older git: what `from` changed since the two parted. Where
    a folder may have been renamed, it can't be told where the files go. */
async function unmerged(host: Host, cwd: string, from: string, base?: string): Promise<string[]> {
  const all = base ?? (await run(host, cwd, [READ_ONLY, 'merge-base', '--all', 'HEAD', from], 'git merge-base')).stdout
  const [fork, another] = all.trim().split('\n')
  if (another) throw new Error(`the two parted more than once, ${BEYOND}`)
  const top = await topOf(host, cwd)
  for (const [side, other] of [
    [from, 'HEAD'],
    ['HEAD', from],
  ]) {
    const added = ['--no-ext-diff', '--no-renames', '--name-only', '--diff-filter=A', '-z']
    const into = [...foldersOf(await pathsOf(host, top, [READ_ONLY, 'diff', ...added, fork, side]))]
    if (into.length === 0) continue
    // `-t`: also one whose own folder is asked for too.
    const foldersIn = async (commit: string) =>
      new Set(await pathsOf(host, top, [READ_ONLY, 'ls-tree', '-d', '-t', '--name-only', '-z', commit, '--', ...into]))
    const [before, there] = [await foldersIn(fork), await foldersIn(other)]
    const gone = into.find((folder) => before.has(folder) && !there.has(folder))
    if (gone !== undefined) throw new Error(`${gone} is gone on one side and has a new file on the other, ${BEYOND}`)
  }
  return [fork, from]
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
    // With those settings a merge can be made anew too, and bring one itself.
    [READ_ONLY, 'log', '--format=', '--no-show-signature', ...(isPlain ? [] : ['-c']), ...NAMES, ...anew],
  ])
}

const hasCommit = async (host: Host, cwd: string) =>
  (await git(host, cwd, [READ_ONLY, 'rev-parse', '--quiet', '--verify', 'HEAD'])).exit_code === 0

/** The paths that `look` lists. */
async function pathsOf(host: Host, top: string, look: Look): Promise<string[]> {
  const args: Look = look[1] === 'ls-tree' ? look : [...look, '--']
  const out = await run(host, top, args, `git ${look[1]}`)
  if (out.stdout_truncated) {
    throw new Error('too many files change to see whether one that is in no commit is replaced: use a terminal')
  }
  return out.stdout.split('\0').filter(Boolean)
}

/** Every folder that one of `paths` lies in. */
function foldersOf(paths: Iterable<string>): Set<string> {
  const folders = new Set<string>()
  for (const path of paths) {
    for (let end = path.lastIndexOf('/'); end > 0; end = path.lastIndexOf('/', end - 1)) folders.add(path.slice(0, end))
  }
  return folders
}

/** Refuses when a path one of `looks` names is a file here that is in no
    commit, or lies below one, or is a folder with such files. */
async function refuse(host: Host, cwd: string, looks: readonly Look[]): Promise<void> {
  const top = await topOf(host, cwd)
  const brought = new Set<string>()
  for (const look of looks) for (const path of await pathsOf(host, top, look)) brought.add(path)
  // On such a disk, as a Mac's, `claude.md` is `CLAUDE.md`.
  const asked = await git(host, top, [READ_ONLY, 'config', '--type=bool', 'core.ignorecase'])
  const anyCase = asked.stdout.trim() === 'true'
  const fold = (path: string) => (anyCase ? path.toLowerCase() : path)
  const find = (paths: Iterable<string>, ...flags: string[]) =>
    untracked(host, top, anyCase ? [...paths].map((path) => `:(icase,literal)${path}`) : literal([...paths]), flags)
  const folders = foldersOf(brought)
  const names = new Set([...folders].map(fold))
  const lost = new Set([
    ...(await find(brought)),
    // Once more by git's own rule, which alone looks into a repository that
    // lies in an ignored folder.
    ...(await find(brought, '--ignored', '--exclude-standard')),
    // A file, or a link, where a folder comes. Whole folders end in a slash.
    ...(await find(folders, '--directory')).filter((path) => names.has(fold(path))),
  ])
  if (lost.size === 0) return
  const it = lost.size === 1 ? 'it' : 'them'
  throw new Error(
    `git would replace ${someOf([...lost])} without a copy, and no commit has ${it}: move ${it} elsewhere first`,
  )
}

/** The files of no commit that `specs` name. */
async function untracked(host: Host, top: string, specs: readonly string[], flags: string[]): Promise<string[]> {
  if (specs.length > AT_ONCE) return halves(host, top, specs, flags)
  if (specs.length === 0) return []
  const args = ['-z', '--others', ...flags, '--', ...specs]
  const out = await run(host, top, [READ_ONLY, 'ls-files', ...args], 'git ls-files')
  if (out.stdout_truncated && specs.length > 1) return halves(host, top, specs, flags)
  // One path with more than fits is a folder, and the first of its files will do.
  return out.stdout_truncated ? [`${out.stdout.split('\0')[0]}/`] : out.stdout.split('\0').filter(Boolean)
}

async function halves(host: Host, top: string, specs: readonly string[], flags: string[]): Promise<string[]> {
  const half = Math.ceil(specs.length / 2)
  return [
    ...(await untracked(host, top, specs.slice(0, half), flags)),
    ...(await untracked(host, top, specs.slice(half), flags)),
  ]
}

/** Up to three of `files`, or the first and how many more. */
export const someOf = (files: readonly string[]) =>
  files.length > 3 ? `${files[0]} and ${files.length - 1} more files` : files.join(', ')
