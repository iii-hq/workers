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
/** What a `git diff` or `git log` needs to name nothing but such paths. */
const only = (kind: string) => ['--no-ext-diff', '--no-renames', '--name-only', `--diff-filter=${kind}`, '-z']
/** The paths it leaves with something in them. */
const NAMES = only('d')
/** The commits a rebase makes anew, in its order, each with its parent. */
const IN_ORDER = ['--reverse', '--topo-order', '--no-merges', '--parents']
/** A read of paths. */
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
  const { code, tree, failed } = await mergeTree(host, cwd, await startingNothing(host, cwd), 'HEAD', from, base)
  // Before git 2.38, and 2.40 for a revert.
  if (code === 129) return unmerged(host, cwd, from, base)
  if (failed !== null) throw new Error(failed)
  return ['HEAD', tree]
}

async function mergeTree(host: Host, cwd: string, quiet: string[], ours: string, theirs: string, base?: string) {
  const flags = ['--write-tree', '--name-only', '--no-messages', ...(base ? [`--merge-base=${base}`] : [])]
  // No plain read: a partial clone may have to fetch a file for it.
  const out = await git(host, cwd, [...quiet, 'merge-tree', ...flags, ours, theirs], LONG_MS)
  const [tree] = out.stdout.split('\n')
  // 1: it has conflicts, and the tree has those files too.
  const failed = out.exit_code === 1 && tree ? null : failure(out, 'git merge-tree')
  return { code: out.exit_code, tree, failed }
}

const BEYOND = "and this git can't say where its files go: use a terminal, or git 2.40"

/** The same with an older git: what `from` changed since the two parted. Where
    a folder may have been renamed, it can't be told where the files go. */
async function unmerged(host: Host, cwd: string, from: string, base?: string): Promise<string[]> {
  const all = base ?? (await run(host, cwd, [READ_ONLY, 'merge-base', '--all', 'HEAD', from], 'git merge-base')).stdout
  const [fork, another] = all.trim().split('\n')
  if (another) throw new Error(`the two parted more than once, ${BEYOND}`)
  const top = await topOf(host, cwd)
  const changed = async (kind: 'A' | 'D') => [
    ...(await pathsOf(host, top, [READ_ONLY, 'diff', ...only(kind), fork, from])),
    ...(await pathsOf(host, top, [READ_ONLY, 'diff', ...only(kind), fork, 'HEAD'])),
  ]
  const gone = await goneFolder(host, top, changed, [fork], [from, 'HEAD'])
  if (gone !== undefined) throw new Error(`${gone} ${GONE}, ${BEYOND}`)
  return [fork, from]
}

const GONE = 'is gone on one side and has a new file on the other'

/** A folder of `before`, or any without it, that one of `sides` no longer has,
    and that a new file was put in: git may take it for renamed, and put the file
    there. `changed` lists the files that came (`A`) and went (`D`). */
async function goneFolder(
  host: Host,
  top: string,
  changed: (kind: 'A' | 'D') => Promise<string[]>,
  before: string[] | null,
  sides: string[],
): Promise<string | undefined> {
  const left = foldersOf(await changed('D'))
  if (left.size === 0) return undefined
  const into = foldersOf(await changed('A'))
  const both = [...left].filter((folder) => into.has(folder))
  if (both.length === 0) return undefined
  // `-t`: also one whose own folder is asked for too.
  const foldersIn = async (commit: string) =>
    new Set(await pathsOf(host, top, [READ_ONLY, 'ls-tree', '-d', '-t', '--name-only', '-z', commit, '--', ...both]))
  const had = new Set(before ? [] : both)
  for (const commit of before ?? []) for (const folder of await foldersIn(commit)) had.add(folder)
  for (const side of sides) {
    const there = await foldersIn(side)
    const gone = both.find((folder) => had.has(folder) && !there.has(folder))
    if (gone !== undefined) return gone
  }
  return undefined
}

/** The settings for a look that writes objects: it starts no hook, file watcher
    or merge driver of the repository's. The worker sees to that for a plain
    read, and runs these as they are. */
async function startingNothing(host: Host, cwd: string): Promise<string[]> {
  const asked = [READ_ONLY, 'config', '-z', '--name-only', '--get-regexp', '^(hook|merge)\\.']
  const out = await git(host, cwd, asked)
  // 1: there are none.
  const failed = out.exit_code === 1 ? null : failure(out, 'git config')
  if (failed !== null) throw new Error(failed)
  const keys = out.stdout.split('\0').filter((key) => key.split('.').length > 2)
  const names = [...new Set(keys.map((key) => key.slice(0, key.lastIndexOf('.'))))]
  // `-c` ends a name at its first `=`, and U+FFFD stands for what was no UTF-8.
  const odd = names.find((name) => /[=\uFFFD]/.test(name))
  if (odd) throw new Error(`this repository's settings have ${odd}, which can't be switched off for a look`)
  const off = names.map((name) => (name.startsWith('hook.') ? `${name}.enabled=false` : `${name}.driver=false`))
  return ['core.hooksPath=/dev/null', 'core.fsmonitor=', ...off].flatMap((setting) => ['-c', setting])
}

/** What is changed and not committed here as a stash that no list has, made
    without touching a file: its first parent is `HEAD`, its second what is
    staged. Null when nothing is. */
async function changesHere(host: Host, cwd: string): Promise<string | null> {
  const quiet = await startingNothing(host, cwd)
  const out = await run(host, cwd, [READ_ONLY, ...quiet, 'stash', 'create'], 'git stash create')
  return out.stdout.trim() || null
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
  const point = fork?.exit_code === 0 ? fork.stdout.trim() : null
  const parted = point ? [`^${point}`] : []
  // Commits that stand on `onto` already stay as they are, one on the other, and
  // git checks out the last of them. All of them: nothing is replayed.
  let start = await read('rev-parse', `${onto}^{commit}`)
  const range = [branch, `^${onto}`, ...parted]
  // Any of these settings makes git begin at `onto` when a merge is among them.
  const own = ['--get-regexp', '^rebase\\.(updaterefs|rebasemerges|backend)$']
  const hasMerges = (await read('rev-list', '--count', '--merges', ...range)) !== '0'
  const isPlain = !hasMerges || (await git(host, cwd, [READ_ONLY, 'config', ...own])).exit_code !== 0
  for (const line of isPlain ? (await read('rev-list', ...IN_ORDER, ...range)).split('\n') : []) {
    const [commit, parent] = line.split(' ')
    if (parent !== start) break
    start = commit
  }
  // The others are made anew: a file that one brings and a later one takes out
  // again is on disk in between.
  const anew = [...range, `^${start}`]
  const bases = point
    ? [point]
    : (await git(host, cwd, [READ_ONLY, 'merge-base', '--all', onto, branch])).stdout.split('\n')
  // With `--autostash` they come back at the end, as one more commit.
  const changes = await changesHere(host, cwd)
  const gone = await goneInRebase(host, cwd, {
    onto,
    branch,
    anew,
    bases: bases.filter(Boolean),
    changes,
    hasMerges,
  })
  // As git picks them: without one whose change `onto` has already.
  const picks = ['--right-only', '--cherry-pick', `${onto}...${branch}`, ...parted, `^${start}`]
  const looks = gone === undefined ? [] : await replayed(host, cwd, { start, picks, changes, gone })
  await refuse(host, cwd, [
    ...looks,
    [READ_ONLY, 'diff', ...NAMES, 'HEAD', start],
    // With those settings a merge can be made anew too, and bring one itself.
    [READ_ONLY, 'log', '--format=', '--no-show-signature', ...(isPlain ? [] : ['-c']), ...NAMES, ...anew],
  ])
}

/** The folder that a side of a rebase, or one of its commits, may have renamed
    while another put a new file in it. */
async function goneInRebase(
  host: Host,
  cwd: string,
  rebase: {
    onto: string
    branch: string
    anew: string[]
    bases: string[]
    changes: string | null
    hasMerges: boolean
  },
): Promise<string | undefined> {
  const { onto, branch, anew, bases, changes, hasMerges } = rebase
  const top = await topOf(host, cwd)
  // The changes were made on `HEAD`, which may be another branch.
  const pairs = [
    ...bases.map((base) => [base, onto]),
    ...(changes ? [changes, onto, branch].map((side) => ['HEAD', side]) : []),
  ]
  const changed = async (kind: 'A' | 'D') => {
    const looks = [
      [READ_ONLY, 'log', '--format=', '--no-show-signature', ...only(kind), ...anew] satisfies Look,
      ...pairs.map((pair): Look => [READ_ONLY, 'diff', ...only(kind), ...pair]),
    ]
    const paths: string[] = []
    for (const look of looks) for (const path of await pathsOf(host, top, look)) paths.push(path)
    return paths
  }
  // Lines of this branch that a merge joined become one: one of them may have
  // renamed a folder that both only got after the two sides parted.
  const before = hasMerges ? null : [...bases, ...(changes ? ['HEAD'] : [])]
  return goneFolder(host, top, changed, before, [onto, branch, ...(changes ? [changes] : [])])
}

/** `tree` as a commit that no branch has: before 2.45 git merges only those. */
async function asCommit(host: Host, cwd: string, tree: string): Promise<string> {
  const made = ['-c', 'user.name=iii', '-c', 'user.email=iii@localhost', 'commit-tree', tree, '-m', 'a look ahead']
  return (await run(host, cwd, made, 'git commit-tree')).stdout.trim()
}

/** What each of the commits `picks` writes when it is made anew, the first on
    `start`, and `changes` after them: every one is merged without touching a
    file, as the rebase will. */
async function replayed(
  host: Host,
  cwd: string,
  { start, picks, changes, gone }: { start: string; picks: string[]; changes: string | null; gone: string },
): Promise<Look[]> {
  const list = await run(host, cwd, [READ_ONLY, 'rev-list', ...IN_ORDER, ...picks], 'git rev-list')
  const steps = list.stdout.split('\n').filter(Boolean)
  if (changes) steps.push(`${changes} HEAD`)
  const quiet = await startingNothing(host, cwd)
  const looks: Look[] = []
  let on = start
  for (const step of steps) {
    const [commit, parent] = step.split(' ')
    const { code, tree, failed } = await mergeTree(
      host,
      cwd,
      quiet,
      on,
      commit,
      parent ?? (await asCommit(host, cwd, EMPTY_TREE)),
    )
    if (code === 129) throw new Error(`${gone} ${GONE}, ${BEYOND}`)
    if (failed !== null) throw new Error(failed)
    looks.push([READ_ONLY, 'diff', ...NAMES, on, tree])
    on = await asCommit(host, cwd, tree)
  }
  return looks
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
