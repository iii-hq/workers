/* Source-control verbs the explorer offers on top of `git.ts`'s read-only
   plumbing: stage, unstage, discard, commit, stash, patches, .gitignore,
   tags, and a file-at-ref read for the compare view. Everything goes through `shell::exec` in argv
   form, cwd-scoped to the browsed root, so nothing is shell-tokenized. */

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { coderDelete, coderReadFile, coderWriteFile, joinPath } from './coder'
import { type CommitPlan, commitPlan } from './commit-conflicts'
import { commitStaging } from './commit-staging'
import { type GitChange, type GitFileStatus, IN_ENGLISH, READ_ONLY } from './git'
import { isMissingFileError } from './load-error'
import { basename } from './paths'

interface ExecResponse {
  exit_code: number | null
  stdout: string
  stderr: string
  timed_out: boolean
  stdout_truncated: boolean
  stderr_truncated: boolean
}

/** The reads sent through `git`, which go out as `READ_ONLY`: the worker then
    starts none of the programs the repository's settings name. */
const READS = new Set([
  'check-attr',
  'diff',
  'diff-tree',
  'for-each-ref',
  'log',
  'ls-files',
  'ls-tree',
  'merge-base',
  'reflog',
  'rev-list',
  'rev-parse',
  'show',
])

/** The verbs sent through `git` that write files on disk in the folder it runs in. */
const WRITES_FILES = new Set(['apply', 'merge', 'pull', 'rebase', 'restore', 'revert', 'stash', 'switch'])

function isRead(args: string[]): boolean {
  let at = 0
  while (args[at] === '-c') at += 2
  return READS.has(args[at])
}

/** `git` in `cwd`. `stdin` is fed to it; `env` adds to its environment. */
export async function git(
  host: Host,
  cwd: string,
  args: string[],
  timeoutMs = 30_000,
  options: { stdin?: string; env?: Record<string, string> } = {},
): Promise<ExecResponse> {
  const out = await host.iii.call<ExecResponse>(
    'shell::exec',
    {
      command: 'git',
      args: isRead(args) ? [READ_ONLY, ...args] : args,
      cwd,
      timeout_ms: timeoutMs,
      ...(options.stdin === undefined ? {} : { stdin: options.stdin }),
      env: { ...IN_ENGLISH, ...options.env },
    },
    // The bus must outwait the command: a push can take the whole cap.
    { timeoutMs: timeoutMs + 10_000 },
  )
  if (WRITES_FILES.has(args[0])) await settleFiltered(host, cwd)
  return out
}

/** Sees to it that a file with a filter, as with Git LFS, shows as changed
    only when it is. A read runs no filter, so one written in the same second
    as the index looks changed, until an ordinary git compares it in a later
    second and notes in the index that it is not. */
export async function settleFiltered(host: Host, cwd: string): Promise<void> {
  try {
    const filtered = await git(host, cwd, ['ls-files', '-m', '-z', '--', ':/', ':(top,exclude,attr:!filter)'])
    if (filtered.exit_code !== 0 || filtered.stdout === '') return
    await new Promise((resolve) => setTimeout(resolve, 1_000))
    await git(host, cwd, ['update-index', '-q', '--refresh'], 120_000)
  } catch {
    // What was done stands; such a file may show as changed.
  }
}

/** The value of git attribute `name` for each of `paths`; null when git did
    not answer for every one. */
export async function gitAttribute(
  host: Host,
  cwd: string,
  name: string,
  paths: readonly string[],
): Promise<string[] | null> {
  const out = await git(host, cwd, ['check-attr', '-z', '--stdin', name], undefined, { stdin: paths.join('\0') })
  // `<path> NUL <name> NUL <value> NUL` for each path, or it was not all read.
  const fields = out.stdout.split('\0')
  if (out.exit_code !== 0 || fields.length !== paths.length * 3 + 1) return null
  return paths.map((_, i) => fields[i * 3 + 2])
}

/** Those of `paths` a filter rewrites on their way into a commit. A read runs
    no filter, so its diff has such a file as it is on disk, with whatever the
    filter keeps out of commits: nothing to hand on. */
export async function gitFiltered(host: Host, root: string, paths: readonly string[]): Promise<string[]> {
  const values = await gitAttribute(host, root, 'filter', paths)
  if (values === null) throw new Error('git did not say which files have a filter')
  return paths.filter((_, i) => !['unspecified', 'unset', 'set'].includes(values[i]))
}

/** Another git process (an agent's, another editor's) holding `index.lock`. */
export function isIndexLocked(stderr: string): boolean {
  return /index\.lock|could not write index/i.test(stderr)
}

/** Why a git that ended failed; null when it didn't. */
export function failure(out: ExecResponse, operation: string): string | null {
  if (out.timed_out) return `${operation} timed out`
  if (out.exit_code === null) return `${operation} terminated without an exit code`
  if (out.exit_code !== 0) {
    const detail = out.stderr.trim()
    if (isIndexLocked(detail)) return 'another git process kept this repository locked; try again in a moment'
    // git says this one on stdout, such as of a conflict settled to what HEAD has.
    if (operation === 'git commit' && /nothing (added )?to commit|no changes added to commit/.test(out.stdout)) {
      return 'nothing to commit: the files are as in the last commit. If one is still in conflict, roll it back to settle it'
    }
    return detail || `${operation} exited ${out.exit_code}`
  }
  return null
}

/** Waits between attempts while another process holds `index.lock`: other
    editors, agents and terminals in the same repository run git too, and
    their locks last milliseconds. ~2.5 s in all before giving up. */
export const LOCK_RETRY_DELAYS_MS = [150, 300, 600, 1500]

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/** Run one mutating git command. Git takes `index.lock` before it changes
    anything and gives up untouched when the lock is held, so a lock failure
    is retried; `safeToRetry` lets a caller veto that when a command may have
    got further (a stash that already stored its entry). */
export async function run(
  host: Host,
  root: string,
  args: string[],
  operation: string,
  timeoutMs?: number,
  safeToRetry: () => Promise<boolean> = async () => true,
): Promise<ExecResponse> {
  for (let attempt = 0; ; attempt++) {
    const out = await git(host, root, args, timeoutMs)
    const message = failure(out, operation)
    if (message === null) return out
    const locked = out.exit_code !== 0 && isIndexLocked(out.stderr)
    if (!locked || attempt >= LOCK_RETRY_DELAYS_MS.length || !(await safeToRetry())) throw new Error(message)
    await sleep(LOCK_RETRY_DELAYS_MS[attempt])
  }
}

/** Paths as git's pathspecs that match nothing else: as a plain one,
    `[id].ts` also names `i.ts`. */
export const literal = (paths: readonly string[]) => paths.map((path) => `:(literal)${path}`)

/** `git add -A -- <paths>`: stages modifications, additions and
    deletions alike. Paths are root-relative; `--` keeps a name that looks
    like an option honest. */
export async function gitStage(host: Host, root: string, paths: readonly string[]): Promise<void> {
  if (paths.length === 0) return
  await run(host, root, ['add', '-A', '--', ...literal(paths)], 'git add')
}

export async function gitStageAll(host: Host, root: string): Promise<void> {
  await run(host, root, ['add', '-A', '--', '.'], 'git add')
}

/** Take paths out of the index. `git restore --staged` needs a HEAD; an
    unborn repository falls back to `git rm --cached`. */
export async function gitUnstage(host: Host, root: string, paths: readonly string[]): Promise<void> {
  if (paths.length === 0) return
  const out = await git(host, root, ['restore', '--staged', '--', ...literal(paths)])
  if (out.exit_code === 0) return
  const fallback = await git(host, root, ['rm', '-q', '--cached', '-r', '--', ...literal(paths)])
  const message = failure(fallback, 'git unstage')
  if (message !== null) throw new Error(out.stderr.trim() || message)
}

export async function gitUnstageAll(host: Host, root: string): Promise<void> {
  const out = await git(host, root, ['reset', '-q', '--', '.'])
  const message = failure(out, 'git reset')
  if (message !== null) throw new Error(message)
}

/** The plan for throwing away one change. Untracked files are simply
    removed; a rename restores its source and drops the new name; anything
    tracked goes back to HEAD in both index and worktree. */
export type DiscardStep =
  | { kind: 'delete'; path: string }
  | { kind: 'restore'; path: string }
  | { kind: 'restore-rename'; from: string; path: string }
  | { kind: 'unstage-delete'; path: string }

export function discardStep(change: Pick<GitChange, 'path' | 'status' | 'staged' | 'from'>): DiscardStep {
  if (change.status === 'untracked') return { kind: 'delete', path: change.path }
  if (change.status === 'added') return { kind: 'unstage-delete', path: change.path }
  if (change.status === 'renamed' && change.from !== undefined) {
    return { kind: 'restore-rename', from: change.from, path: change.path }
  }
  return { kind: 'restore', path: change.path }
}

/** Discard working-tree (and index) changes for the given files in a few
    calls for the lot, in each change's own order: every restore, then
    every unstage, then every delete. A call that fails is retried file by
    file, so a failure names its file, and a failed change skips the rest
    of its steps. `keepAdded` only un-adds an added file, leaving it on disk
    as unversioned (the Rollback dialog's unticked "Delete local copies of
    added files"). */
export async function gitDiscard(
  host: Host,
  root: string,
  changes: readonly Pick<GitChange, 'path' | 'status' | 'staged' | 'from'>[],
  options: { keepAdded?: boolean } = {},
): Promise<{ path: string; error: string | null }[]> {
  const steps = changes.map(discardStep)
  const failed = new Map<string, string>()
  await discardBatch(
    steps.flatMap((step) =>
      step.kind === 'restore'
        ? [{ change: step.path, path: step.path }]
        : step.kind === 'restore-rename'
          ? [{ change: step.path, path: step.from }]
          : [],
    ),
    async (paths) => {
      await run(
        host,
        root,
        ['restore', '--source=HEAD', '--staged', '--worktree', '--', ...literal(paths)],
        'git restore',
      )
      return []
    },
    failed,
  )
  await discardBatch(
    steps
      .filter((step) => step.kind === 'unstage-delete' || step.kind === 'restore-rename')
      .map((step) => ({ change: step.path, path: step.path })),
    async (paths) => {
      await gitUnstage(host, root, paths)
      return []
    },
    failed,
  )
  await discardBatch(
    steps
      .filter((step) => step.kind !== 'restore' && !(options.keepAdded && step.kind === 'unstage-delete'))
      .map((step) => ({ change: step.path, path: step.path })),
    async (paths) => {
      const results = await coderDelete(
        host,
        paths.map((path) => joinPath(root, path)),
        false,
      )
      return paths.map((_, index) => {
        const result = results[index]
        return result && !result.success ? (result.error?.message ?? 'delete failed') : null
      })
    },
    failed,
  )
  return changes.map((change) => ({ path: change.path, error: failed.get(change.path) ?? null }))
}

/** One discard step over many paths, each tied to the change it undoes.
    `call` fails outright, or resolves to the failures it can name per path
    (by index; none listed means none failed). */
async function discardBatch(
  targets: readonly { change: string; path: string }[],
  call: (paths: string[]) => Promise<readonly (string | null)[]>,
  failed: Map<string, string>,
): Promise<void> {
  const live = targets.filter((target) => !failed.has(target.change))
  if (live.length === 0) return
  try {
    const errors = await call(live.map((target) => target.path))
    live.forEach((target, index) => {
      const error = errors[index]
      if (error) failed.set(target.change, error)
    })
  } catch (error) {
    if (live.length === 1) {
      failed.set(live[0].change, errorMessage(error))
      return
    }
    for (const target of live) await discardBatch([target], call, failed)
  }
}

/** Commit what is staged. */
export async function gitCommit(host: Host, root: string, message: string): Promise<string> {
  const trimmed = message.trim()
  if (trimmed === '') throw new Error('a commit message is required')
  await run(host, root, ['commit', '-q', '-m', trimmed], 'git commit')
  const out = await run(host, root, ['rev-parse', '--short', 'HEAD'], 'git rev-parse')
  return out.stdout.trim()
}

/** One commit from the Commit panel: exactly the ticked paths, whatever the index holds. */
export interface CommitRequest {
  message: string
  /** Root-relative; a rename lists both its source and its destination. */
  paths: readonly string[]
  amend: boolean
  /** `--signoff`: a Signed-off-by trailer. */
  signOff: boolean
  /** `--no-verify`: skip the pre-commit and commit-msg hooks. */
  noVerify: boolean
  /** `--author`, when set: `Name <email>` or a pattern git resolves. */
  author: string
}

/** The git commands a commit runs, in order. Ticked unversioned files have
    to be added before git will commit them by path; `git commit -- <paths>`
    then records the working copy of just those paths (`--only` is the default
    with paths), so the other staged or unstaged changes stay put. An amend
    with nothing ticked rewrites only the message (`--only`, no paths). With
    a `plan` without paths to commit, the commit names none: git takes a
    merge or a cherry-pick only that way. */
export function commitCommands(
  request: CommitRequest,
  plan: CommitPlan = { stage: request.paths, only: request.paths },
): string[][] {
  const message = request.message.trim()
  if (message === '') throw new Error('a commit message is required')
  if (request.paths.length === 0 && !request.amend) throw new Error('select the changes to commit')
  const flags = [
    ...(request.amend ? ['--amend'] : []),
    ...(request.signOff ? ['--signoff'] : []),
    ...(request.noVerify ? ['--no-verify'] : []),
    ...(request.author.trim() ? [`--author=${request.author.trim()}`] : []),
  ]
  if (request.paths.length === 0) return [['commit', '-q', ...flags, '--only', '-m', message]]
  return [
    ...(plan.stage.length > 0 ? [['add', '-A', '--', ...literal(plan.stage)]] : []),
    ['commit', '-q', ...flags, '-m', message, ...(plan.only ? ['--', ...literal(plan.only)] : [])],
  ]
}

/** Run a commit request; returns the new short sha. Files in conflict are
    checked first: `git add` would mark them resolved as they are. A commit
    git refuses leaves the index as it was. */
export async function gitCommitChanges(host: Host, root: string, request: CommitRequest): Promise<string> {
  commitCommands(request) // an empty message or selection fails before git is asked
  const plan = await commitPlan(host, root, request.paths, request.amend)
  const staging = await commitStaging(host, root, plan)
  try {
    for (const args of commitCommands(request, { ...plan, stage: staging.stage })) {
      // Hooks may run a formatter or the test suite: give them the long cap.
      await run(host, root, args, `git ${args[0]}`, 120_000)
    }
  } catch (refused) {
    try {
      await staging.putBack()
    } catch (error) {
      throw new Error(`${errorMessage(refused)} (and the ticked files may still be staged: ${errorMessage(error)})`)
    }
    throw refused
  }
  const out = await run(host, root, ['rev-parse', '--short', 'HEAD'], 'git rev-parse')
  return out.stdout.trim()
}

/** A new commit that undoes `sha`. */
export async function gitRevert(host: Host, root: string, sha: string): Promise<void> {
  await run(host, root, ['revert', '--no-edit', sha], 'git revert', 120_000)
}

/** A branch at `at`, without switching to it. */
export async function gitCreateBranch(host: Host, root: string, name: string, at: string): Promise<void> {
  await run(host, root, ['branch', name.trim(), at], 'git branch')
}

export interface StashRequest {
  message: string
  includeUntracked: boolean
  /** Only these root-relative paths (a rename lists both ends); empty stashes the whole working tree. */
  paths?: readonly string[]
}

/** `git stash push`, limited to `paths` when given: the rest of the working tree stays as it is. */
export function stashPushArgs(request: StashRequest): string[] {
  const message = request.message.trim()
  const paths = request.paths ?? []
  return [
    'stash',
    'push',
    ...(request.includeUntracked ? ['--include-untracked'] : []),
    ...(message ? ['-m', message] : []),
    ...(paths.length > 0 ? ['--', ...literal(paths)] : []),
  ]
}

/** The newest stash's object id, or '' when there is none. */
async function stashTip(host: Host, root: string): Promise<string> {
  const out = await git(host, root, ['--no-optional-locks', 'rev-parse', '-q', '--verify', 'refs/stash'])
  return out.exit_code === 0 ? out.stdout.trim() : ''
}

/** Sets the changes aside; false when there were none. */
export async function gitStashPush(host: Host, root: string, request: StashRequest): Promise<boolean> {
  // A lock failure is retried only while no new stash entry exists: one that
  // got as far as storing it must not be stashed a second time.
  const before = await stashTip(host, root)
  const out = await run(
    host,
    root,
    stashPushArgs(request),
    'git stash',
    undefined,
    async () => (await stashTip(host, root)) === before,
  )
  // The whole answer: git repeats the message of one it made.
  return out.stdout.trim() !== 'No local changes to save'
}

/** The ids of every stash, newest first. */
async function stashIds(host: Host, root: string): Promise<string[]> {
  const out = await run(host, root, ['stash', 'list', '--format=%H'], 'git stash list')
  return out.stdout.split('\n').filter(Boolean)
}

/** What git calls the stash `sha` right now. `stash@{n}` counts from the
    newest, and every worktree of a repository adds to the same list, so the
    name of a moment ago can be another stash by now. */
async function stashRef(host: Host, root: string, sha: string): Promise<string> {
  const at = (await stashIds(host, root)).indexOf(sha)
  if (at < 0) throw new Error('this stash is no longer there')
  return `stash@{${at}}`
}

/** `git stash apply` or, with `pop`, apply and drop on success; `index`
    stages again what was staged when the stash was made. */
export async function gitStashApply(host: Host, root: string, sha: string, pop: boolean, index = false): Promise<void> {
  // git would apply one that was dropped long ago too.
  await stashRef(host, root, sha)
  await run(host, root, ['stash', 'apply', ...(index ? ['--index'] : []), sha], 'git stash apply')
  if (pop) await dropApplied(host, root, sha)
}

/** Its changes are on disk already: a failure from here on is only the list's. */
async function dropApplied(host: Host, root: string, sha: string): Promise<void> {
  try {
    await gitStashDrop(host, root, sha)
  } catch (error: unknown) {
    throw new Error(`its changes are here, but it was not dropped: ${errorMessage(error)}`)
  }
}

/** git drops by name alone, and says which one that was. Another one, because a
    stash was made since the name was read, goes back. */
export async function gitStashDrop(host: Host, root: string, sha: string): Promise<void> {
  for (let tries = 0; tries < 3; tries += 1) {
    const out = await run(host, root, ['stash', 'drop', await stashRef(host, root, sha)], 'git stash drop')
    const dropped = /\(([0-9a-f]{40,})\)/.exec(out.stdout)?.[1]
    if (dropped === undefined) throw new Error('git did not say which stash it dropped: look at the list')
    if (dropped === sha) return
    try {
      const subject = (await run(host, root, ['log', '-1', '--format=%s', dropped], 'git log')).stdout.trim()
      await run(host, root, ['stash', 'store', '-m', subject, dropped], 'git stash store')
    } catch (error: unknown) {
      throw new Error(
        `a stash made in this moment was dropped instead: bring it back with “git stash store ${dropped}” (${errorMessage(error)})`,
      )
    }
  }
  throw new Error('other stashes keep coming in: try again')
}

/** Drops every stash, if they still are the `shown` ones: the person agreed to
    those. What `git stash clear` does, as long as the newest stays the newest. */
export async function gitStashClear(host: Host, root: string, shown: readonly string[]): Promise<void> {
  const changed = 'the stashes changed meanwhile: look at the list and clear it again'
  if ((await stashIds(host, root)).join() !== shown.join()) throw new Error(changed)
  if (shown.length === 0) return
  try {
    await run(host, root, ['update-ref', '-d', 'refs/stash', shown[0]], 'git stash clear')
  } catch (error: unknown) {
    throw /but expected/.test(errorMessage(error)) ? new Error(changed) : error
  }
}

const PATCH_FLAGS = ['--binary', '--no-color', '--no-ext-diff', '--no-textconv']
// ponytail: one `git diff --no-index` per unversioned file; past this many
// a patch is refused rather than run for minutes.
export const PATCH_UNVERSIONED_LIMIT = 200

/** The working tree's changes to `tracked` (against HEAD) and the whole of
    the `untracked` files, as one patch with root-relative paths: `git apply`
    in the root takes it back. Rename sources go in `tracked` too. */
export async function gitLocalPatch(
  host: Host,
  root: string,
  tracked: readonly string[],
  untracked: readonly string[],
): Promise<string> {
  if (untracked.length > PATCH_UNVERSIONED_LIMIT) {
    throw new Error(`${untracked.length} unversioned files are too many for one patch`)
  }
  const [filtered, ...more] = await gitFiltered(host, root, [...tracked, ...untracked])
  if (filtered !== undefined) {
    const what = more.length === 0 ? filtered : `${filtered} and ${more.length} more`
    throw new Error(
      `leave out ${what}: a git filter changes such a file on commit, and a patch would have it as on disk`,
    )
  }
  const parts: string[] = []
  const take = (out: ExecResponse) => {
    if (out.stdout_truncated) throw new Error('the changes are too large to use here')
    parts.push(out.stdout)
  }
  if (tracked.length > 0) {
    // Literal: a name read as a pattern (`[id].tsx`) brings in files that were not selected.
    const args = ['--no-optional-locks', 'diff', 'HEAD', '--relative', '-M', ...PATCH_FLAGS, '--', ...literal(tracked)]
    take(await run(host, root, args, 'git diff'))
  }
  for (const path of untracked) {
    // Exits 1 when the two differ, which a new file always does.
    const args = ['--no-optional-locks', 'diff', '--no-index', ...PATCH_FLAGS, '--', '/dev/null', path]
    const out = await git(host, root, args)
    if (out.exit_code !== 1) {
      const message = failure(out, 'git diff')
      if (message !== null) throw new Error(message)
    }
    take(out)
  }
  const patch = parts.join('')
  if (patch.trim() === '') throw new Error('there are no changes to put in a patch')
  return patch
}

/** A root-relative path as a line of the root's .gitignore: anchored with a
    leading `/`, git's pattern characters and trailing spaces escaped so it
    matches that one path. A folder keeps its trailing `/`. */
export function ignorePattern(path: string): string {
  return `/${path.replace(/[\\*?[\]]/g, '\\$&').replace(/ (?= *$)/g, '\\ ')}`
}

/** `existing` with a line for each path it does not list yet, and how many
    that is; null when it lists them all. */
export function withIgnored(existing: string, paths: readonly string[]): { content: string; added: number } | null {
  const lines = new Set(existing.split(/\r?\n/))
  const added = [...new Set(paths.map(ignorePattern))].filter((line) => !lines.has(line))
  if (added.length === 0) return null
  // A CRLF file stays CRLF rather than ending up with mixed line endings.
  const eol = existing.includes('\r\n') ? '\r\n' : '\n'
  const base = existing === '' || existing.endsWith('\n') ? existing : `${existing}${eol}`
  return { content: `${base}${added.join(eol)}${eol}`, added: added.length }
}

/** Lists root-relative `paths` in the root's .gitignore, made when missing.
    Resolves to how many lines were added. */
export async function gitIgnore(host: Host, root: string, paths: readonly string[]): Promise<number> {
  const file = joinPath(root, '.gitignore')
  let existing = ''
  let mode: number | null = null
  let revision: string | null = null
  try {
    const out = await coderReadFile(host, file, { maxOutputBytes: 8 * 1024 * 1024 })
    if (out.is_utf8 === false || out.more_lines) throw new Error('.gitignore is too large or not text')
    existing = out.content ?? ''
    mode = out.mode ?? null
    revision = out.revision ?? null
  } catch (err) {
    // The bus rejects with the handler's error body, not an Error.
    if (!isMissingFileError(errorMessage(err))) throw err
  }
  const next = withIgnored(existing, paths)
  if (next === null) return 0
  // Against the revision read: an edit made since fails the write rather than being lost.
  const result = await coderWriteFile(host, file, next.content, mode, revision)
  if (!result.success) throw new Error(result.error?.message ?? 'could not write .gitignore')
  return next.added
}

/** Check out a new branch at the stash's base and apply it there; drops the stash on success. */
export async function gitStashBranch(host: Host, root: string, name: string, sha: string): Promise<void> {
  await stashRef(host, root, sha)
  await run(host, root, ['stash', 'branch', name.trim(), sha], 'git stash branch')
  await dropApplied(host, root, sha)
}

/** The repository's top level: `git apply` below it skips the paths
    outside the folder it runs in. */
async function topOf(host: Host, cwd: string): Promise<string> {
  return (await run(host, cwd, ['rev-parse', '--show-toplevel'], 'git rev-parse')).stdout.trim()
}

const inRepo = (paths: readonly string[]) => paths.map((path) => `:(top,literal)${path}`)

/** What commit `sha` changed in `paths` (repository-relative), as a patch
    against its first parent (everything for a root commit), binary files
    included and untouched by local diff settings. */
export async function gitCommitPatch(host: Host, cwd: string, sha: string, paths: readonly string[]): Promise<string> {
  const flags = ['--format=', '--binary', '--no-color', '--no-ext-diff', '--no-textconv', '--diff-merges=first-parent']
  const patch = await run(host, cwd, ['show', ...flags, sha, '--', ...inRepo(paths)], 'git show')
  if (patch.stdout_truncated) throw new Error('the changes are too large to use here')
  if (patch.stdout.trim() === '') throw new Error('the commit changed none of these files')
  return patch.stdout
}

/** Applies what commit `sha` changed in `paths` to the working tree only,
    or undoes it (`reverse`): a cherry-pick or a revert of those files,
    neither staged nor committed. The patch applies whole or not at all,
    so a file edited since refuses it rather than half-changing. */
export async function gitApplyCommitChanges(
  host: Host,
  cwd: string,
  sha: string,
  paths: readonly string[],
  reverse: boolean,
): Promise<void> {
  if (paths.length === 0) return
  const top = await topOf(host, cwd)
  const patch = await gitCommitPatch(host, top, sha, paths)
  const args = ['apply', ...(reverse ? ['-R'] : []), '--whitespace=nowarn']
  const out = await git(host, top, args, undefined, { stdin: patch })
  const message = failure(out, 'git apply')
  if (message !== null) throw new Error(message)
}

/** Puts `paths` in the working tree as they are at `sha`, a path absent
    there removed; the index stays. What was in those files is lost. */
export async function gitRestoreFrom(host: Host, cwd: string, sha: string, paths: readonly string[]): Promise<void> {
  if (paths.length === 0) return
  const top = await topOf(host, cwd)
  // A path neither the index nor the commit knows is either gone already
  // (the commit deleted it, and so does the working tree) or a file made
  // again since and never added, which is not git's to remove: git restore
  // refuses both with a bare pathspec error, so tell them apart.
  const known = await run(host, top, ['ls-files', '-z', `--with-tree=${sha}`, '--', ...inRepo(paths)], 'git ls-files')
  const listed = new Set(known.stdout.split('\0'))
  const unknown = paths.filter((path) => !listed.has(path))
  if (unknown.length > 0) {
    const others = await run(host, top, ['ls-files', '-z', '--others', '--', ...inRepo(unknown)], 'git ls-files')
    const onDisk = others.stdout.split('\0').find(Boolean)
    if (onDisk !== undefined) throw new Error(`${basename(onDisk)} is not tracked: left as is`)
  }
  const restorable = paths.filter((path) => listed.has(path))
  if (restorable.length === 0) return
  await run(host, top, ['restore', `--source=${sha}`, '--worktree', '--', ...inRepo(restorable)], 'git restore')
}

export interface GitTagSummary {
  name: string
  sha: string
}

/** Tags, newest first by creation date. */
export async function gitTags(host: Host, root: string): Promise<GitTagSummary[]> {
  const out = await run(
    host,
    root,
    ['for-each-ref', '--sort=-creatordate', '--format=%(refname:short)%00%(objectname)', 'refs/tags/'],
    'git for-each-ref',
  )
  if (out.stdout === '') return []
  const tags: GitTagSummary[] = []
  for (const line of out.stdout.split('\n')) {
    if (line === '') continue
    const [name, sha] = line.split('\0')
    if (!name || !sha) continue
    tags.push({ name, sha })
  }
  return tags
}

/** One side of a compare: the file as committed at `ref`. `null` when the
    path did not exist there (an addition relative to that ref). Throws on
    an unknown ref or binary content. */
export async function gitFileAtRef(host: Host, root: string, ref: string, path: string): Promise<string | null> {
  const out = await git(host, root, ['show', `${ref}:./${path}`])
  if (out.exit_code !== 0) {
    const detail = out.stderr.trim()
    if (/exists on disk, but not in|does not exist in/.test(detail)) return null
    if (/invalid object name|unknown revision|bad revision|not a valid object/i.test(detail)) {
      throw new Error(`unknown revision: ${ref}`)
    }
    throw new Error(detail || `git show exited ${out.exit_code}`)
  }
  if (out.stdout_truncated) throw new Error('file is larger than the shell output cap')
  if (out.stdout.includes('\0') || out.stdout.includes('�')) {
    throw new Error(`binary file: ${path}`)
  }
  return out.stdout
}

/** The letter VS Code puts beside a changed file. */
export function statusLetter(status: GitFileStatus): string {
  switch (status) {
    case 'added':
      return 'A'
    case 'deleted':
      return 'D'
    case 'modified':
      return 'M'
    case 'renamed':
      return 'R'
    case 'untracked':
      return 'U'
    case 'ignored':
      return 'I'
  }
}

export function statusTitle(status: GitFileStatus): string {
  switch (status) {
    case 'added':
      return 'Added'
    case 'deleted':
      return 'Deleted'
    case 'modified':
      return 'Modified'
    case 'renamed':
      return 'Renamed'
    case 'untracked':
      return 'Untracked'
    case 'ignored':
      return 'Ignored'
  }
}
