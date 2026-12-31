/* What a commit asks git right before it stages anything: which files are
   still in conflict, whether their conflict markers are gone, and whether a
   merge, a cherry-pick or a revert is under way, which is committed whole.
   Read fresh each time: the panel's list may be older than a merge an agent
   or a terminal just started. */

import type { Host } from '@iii-dev/console-ui'
import { READ_ONLY } from './git'
import { git, literal, run } from './git-actions'

/** Git's marker length, unless the `conflict-marker-size` attribute sets one. */
const DEFAULT_MARKER_SIZE = 7

/** Index entries read in one go: well below what the worker cuts off. */
const ENTRIES_AT_ONCE = 2_000

const fields = (stdout: string) => stdout.split('\0').filter((field) => field !== '')

/** "a.ts", "a.ts and b.ts", "a.ts, b.ts and 3 more". */
function nameFiles(paths: readonly string[]): string {
  if (paths.length <= 2) return paths.join(' and ')
  return `${paths[0]}, ${paths[1]} and ${paths.length - 2} more`
}

/** One read whose `-z` output must be complete to be of use. */
async function readFields(host: Host, root: string, args: string[], timeoutMs?: number): Promise<string[]> {
  const out = await run(host, root, [READ_ONLY, ...args], `git ${args[0]}`, timeoutMs)
  if (out.stdout_truncated) throw new Error('too many files changed to check them here')
  return fields(out.stdout)
}

/** Every file of the repository git lists as unmerged, relative to `root`:
    one outside it starts with `../`. */
async function unmergedFiles(host: Host, root: string): Promise<string[]> {
  // `<mode> <object> <stage>\t<path>`, one record per stage.
  const records = await readFields(host, root, ['ls-files', '-u', '-z', '--', ':(top)'])
  return [...new Set(records.map((record) => record.slice(record.indexOf('\t') + 1)))]
}

/** Which of these unmerged files are neither on disk nor in HEAD: both sides
    renamed or deleted them, so there is nothing left to resolve. */
async function goneFiles(host: Host, root: string, unmerged: readonly string[]): Promise<Set<string>> {
  if (unmerged.length === 0) return new Set()
  const missing = await readFields(host, root, ['ls-files', '-z', '--deleted', '--', ...literal(unmerged)])
  if (missing.length === 0) return new Set()
  const inHead = new Set(await readFields(host, root, ['ls-tree', '-z', '--name-only', 'HEAD', '--', ...missing]))
  return new Set(missing.filter((path) => !inHead.has(path)))
}

/** Whether a diff made with `--output-indicator-new=~` adds a line that opens
    or closes a conflict. Markers can be longer than `size`: git lengthens
    them when a rename is part of the conflict. `=======` alone does not
    count: it also underlines headings. */
function addsMarker(diff: string, size: number): boolean {
  for (const [, marker] of diff.matchAll(/(?:^|\n)~(<+|>+)(?=[ \t\r\n]|$)/g)) {
    if (marker.length >= size) return true
  }
  return false
}

/** The lines `paths` add to HEAD, read as text: git also merges a file
    marked `-diff`, which its own `diff --check` would skip. */
async function addedLines(host: Host, root: string, paths: readonly string[]) {
  const args = [
    READ_ONLY,
    'diff',
    'HEAD',
    '--text',
    '--no-color',
    '--no-ext-diff',
    '--no-textconv',
    '--submodule=short',
    '--unified=0',
    '--output-indicator-new=~',
    '--',
    ...literal(paths),
  ]
  return run(host, root, args, 'git diff')
}

/** Whether the file on disk holds a marker line. For a file with a filter (Git
    LFS): HEAD has what the filter made of it, so no diff tells its new lines. */
async function holdsMarker(host: Host, root: string, path: string, size: number): Promise<boolean> {
  const pattern = `^(<{${size},}|>{${size},})([[:space:]]|$)`
  const args = [
    READ_ONLY,
    'grep',
    '--no-index',
    '--no-color',
    '-a',
    '-q',
    '-E',
    '-e',
    pattern,
    '--',
    ...literal([path]),
  ]
  const out = await git(host, root, args)
  if (out.exit_code === 0 || out.exit_code === 1) return out.exit_code === 0
  throw new Error(`${path} could not be checked for conflict markers: ${out.stderr.trim() || 'git grep failed'}`)
}

/** Which of these files still hold conflict markers HEAD does not have. */
async function markedFiles(host: Host, root: string, paths: readonly string[]): Promise<string[]> {
  if (paths.length === 0) return []
  const args = [READ_ONLY, 'check-attr', '-z', 'conflict-marker-size', 'filter', '--', ...paths]
  // `<path> NUL <attribute> NUL <value> NUL`, both attributes per path, in the order asked.
  const values = (await run(host, root, args, 'git check-attr')).stdout.split('\0')
  const checks = paths.map((path, index) => {
    const size = Number.parseInt(values[index * 6 + 2] ?? '', 10)
    const filter = values[index * 6 + 5] ?? 'unspecified'
    return {
      path,
      size: size > 0 ? size : DEFAULT_MARKER_SIZE,
      filtered: filter !== 'unspecified' && filter !== 'unset',
    }
  })
  const plain = checks.filter((check) => !check.filtered)
  const marked = new Set<string>()
  for (const { path, size } of checks.filter((check) => check.filtered)) {
    if (await holdsMarker(host, root, path, size)) marked.add(path)
  }
  if (plain.length > 0) {
    // Settled files add no marker, so one read usually clears them all.
    const all = await addedLines(
      host,
      root,
      plain.map((check) => check.path),
    )
    if (all.stdout_truncated || addsMarker(all.stdout, Math.min(...plain.map((check) => check.size)))) {
      for (const { path, size } of plain) {
        const own = await addedLines(host, root, [path])
        if (addsMarker(own.stdout, size)) marked.add(path)
        else if (own.stdout_truncated) {
          throw new Error(
            `${path} is too large to check for conflict markers: once it is resolved, git add it in a terminal`,
          )
        }
      }
    }
  }
  return paths.filter((path) => marked.has(path))
}

/** The operation that has to be committed whole, or null. Git takes no
    partial commit during a merge or a cherry-pick; during a revert it does,
    and forgets the rest of the revert. A rebase that stopped on a conflict is
    none of them: git lets it record a commit in parts. */
async function wholeCommitOf(host: Host, root: string): Promise<'merge' | 'cherry-pick' | 'revert' | null> {
  const [merge, pick, revert] = await Promise.all(
    ['MERGE_HEAD', 'CHERRY_PICK_HEAD', 'REVERT_HEAD'].map((ref) =>
      git(host, root, [READ_ONLY, 'rev-parse', '--verify', '--quiet', ref]),
    ),
  )
  if (merge.exit_code === 0) return 'merge'
  if (pick.exit_code === 0) return 'cherry-pick'
  return revert.exit_code === 0 ? 'revert' : null
}

/** `paths` without the ones gone from both the index and the disk: their
    deletion is staged already, and `git add` stops at a path it cannot find.
    `ignored` leaves out ignored files git no longer tracks, which it refuses
    to add: when the index is committed whole, their deletion is in it. */
async function stageable(host: Host, root: string, paths: readonly string[], ignored: boolean): Promise<string[]> {
  if (paths.length === 0) return []
  const known = new Set(
    await readFields(
      host,
      root,
      ['ls-files', '-z', '--cached', '--others', ...(ignored ? ['--exclude-standard'] : []), '--', ...literal(paths)],
      // Thousands of paths take git a while, as they do `git add`.
      120_000,
    ),
  )
  return paths.filter((path) => known.has(path))
}

/** Those of the `staged` paths that are submodules out of conflict. `git merge`
    records a submodule's new commit but leaves its folder at the old one, which
    `git add` would put back. */
async function stagedSubmodules(host: Host, root: string, staged: readonly string[]): Promise<Set<string>> {
  const found = new Set<string>()
  // In parts: a merge can stage more files than one answer lists.
  for (let at = 0; at < staged.length; at += ENTRIES_AT_ONCE) {
    const part = literal(staged.slice(at, at + ENTRIES_AT_ONCE))
    for (const entry of await readFields(host, root, ['ls-files', '-s', '-z', '--', ...part], 120_000)) {
      // `<mode> <object> <stage>\t<name>`
      if (/^160000 \w+ 0\t/.test(entry)) found.add(entry.slice(entry.indexOf('\t') + 1))
    }
  }
  return found
}

interface WholeCommit {
  /** Staged files that have no row: on disk they are back to what HEAD holds,
      and the commit takes them as they are there, like any other. */
  unlisted: readonly string[]
  /** What it takes as it is staged, not as it is on disk. */
  asStaged: ReadonlySet<string>
}

/** Refuses a whole commit that would take along something the panel does
    not show as ticked: an open conflict, a staged file left unticked, or
    anything outside `root`, which the panel cannot show at all. */
async function checkWhole(
  host: Host,
  root: string,
  operation: string,
  open: readonly string[],
  ticked: ReadonlySet<string>,
): Promise<WholeCommit> {
  const whole = `a ${operation} is committed whole, and`
  const elsewhere = 'open the top folder of the repository to commit it'
  const [are, them] = open.length === 1 ? ['is', 'it'] : ['are', 'them']
  if (open.length > 0) {
    const outside = open.some((path) => path.startsWith('../'))
    throw new Error(
      `${whole} ${nameFiles(open)} ${are} still in conflict: ${outside ? elsewhere : `resolve and tick ${them} first`}`,
    )
  }
  const names = ['diff', '--name-only', '--no-renames', '-z', 'HEAD']
  const [prefix, staged, listed] = await Promise.all([
    run(host, root, [READ_ONLY, 'rev-parse', '--show-prefix'], 'git rev-parse'),
    readFields(host, root, [...names, '--no-relative', '--cached']),
    readFields(host, root, [...names, '--relative', '--', '.']),
  ])
  const below = prefix.stdout.replace(/\r?\n$/, '')
  const outside = staged.filter((path) => !path.startsWith(below))
  if (outside.length > 0) {
    throw new Error(`${whole} this one also changes ${nameFiles(outside)} outside this folder: ${elsewhere}`)
  }
  const visible = new Set(listed)
  const here = staged.map((path) => path.slice(below.length))
  const unticked = here.filter((path) => !ticked.has(path))
  const left = unticked.filter((path) => visible.has(path))
  if (left.length > 0) {
    throw new Error(
      `${whole} ${nameFiles(left)} ${left.length === 1 ? 'belongs' : 'belong'} to it: tick ${left.length === 1 ? 'it' : 'them'} too`,
    )
  }
  return {
    unlisted: unticked.filter((path) => !visible.has(path)),
    asStaged: await stagedSubmodules(host, root, here),
  }
}

/** What a commit stages first, and the paths it then names: none (`null`)
    when it commits the index whole. */
export interface CommitPlan {
  stage: readonly string[]
  only: readonly string[] | null
}

/** How to commit the ticked `paths`. Refuses a file whose conflict markers
    are still there, and a merge that would take along something unticked. */
export async function commitPlan(
  host: Host,
  root: string,
  paths: readonly string[],
  amend: boolean,
): Promise<CommitPlan> {
  const [unmerged, found] = await Promise.all([unmergedFiles(host, root), wholeCommitOf(host, root)])
  // `git revert -n` leaves its mark without a conflict, and git amends then.
  const operation = found === 'revert' && amend ? null : found
  if (operation !== null && amend) {
    throw new Error(`a ${operation} is under way: finish it before you amend a commit`)
  }
  const ticked = new Set(paths)
  const gone = await goneFiles(host, root, unmerged)
  const conflicts = unmerged.filter((path) => !gone.has(path))
  const marked = await markedFiles(
    host,
    root,
    conflicts.filter((path) => ticked.has(path)),
  )
  if (marked.length > 0) {
    throw new Error(
      `${nameFiles(marked)} still ${marked.length === 1 ? 'has' : 'have'} conflict markers (<<<<<<< or >>>>>>>): resolve them, then commit. If they belong there, git add the file in a terminal`,
    )
  }
  const { unlisted, asStaged }: WholeCommit =
    operation === null
      ? { unlisted: [], asStaged: new Set() }
      : await checkWhole(
          host,
          root,
          operation,
          conflicts.filter((path) => !ticked.has(path)),
          ticked,
        )
  const only = paths.filter((path) => !gone.has(path))
  // `git commit --` with no path after it would commit the whole index.
  if (operation === null && paths.length > 0 && only.length === 0) {
    throw new Error(`${nameFiles(paths)} ${paths.length === 1 ? 'is' : 'are'} gone: there is nothing to commit`)
  }
  return {
    // Staging a file that is gone only takes its conflict off git's list.
    stage: [
      ...(await stageable(
        host,
        root,
        [...only, ...unlisted].filter((path) => !asStaged.has(path)),
        operation !== null,
      )),
      ...gone,
    ],
    only: operation === null ? only : null,
  }
}
