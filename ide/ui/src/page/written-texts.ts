/* What the `writing` worker is asked for besides the commit message: a
   branch's name and a stash's message. Each gathers the little it needs for
   that and leaves out the files the IDE keeps protected, such as `.env`. */

import type { Host } from '@iii-dev/console-ui'
import { coderInfo } from './coder'
import { type GitComparisonEntry, gitChanges, READ_ONLY } from './git'
import { git } from './git-actions'
import { type GitStash, gitDescribeChanges, gitStashFiles } from './git-log'
import { isProtectedPath } from './protected-paths'
import type { MessageChange } from './use-commit-message'
import { writingScope } from './writing-scope'

type Entry = Pick<GitComparisonEntry, 'path' | 'status' | 'renameFrom'>

/** A text written before, and what to do with it. */
export interface Revision {
  previous: string
  change: MessageChange
}

/** Writes a text, or changes `revision`. An error's message is for the person. */
export type Write = (revision?: Revision) => Promise<string>

/** A name needs far less of a diff than a commit message does. */
const DIFF_BUDGET = 10_000
const RECENT_BRANCHES = 12

async function ask(host: Host, root: string, id: string, text: string, revision?: Revision): Promise<string> {
  const scope = await writingScope(host, root)
  const out = await host.iii.call<{ text: string }>(id, { text, scope, ...revision }, { timeoutMs: 130_000 })
  return out.text
}

/** The top of the checkout and the folder itself, as git names them: without
    links on the way, like the worker's base paths. */
async function whereIs(host: Host, root: string): Promise<{ top: string; here: string }> {
  const out = await git(host, root, [READ_ONLY, 'rev-parse', '--show-toplevel', '--show-prefix'])
  const [top, below = ''] = out.stdout.split('\n')
  if (out.exit_code !== 0 || !top) throw new Error("The changes can't be read right now.")
  return { top, here: below === '' ? top : `${top}/${below.replace(/\/$/, '')}` }
}

/** What the changes are. Of the files the IDE keeps protected only the names. */
export async function describeChanges(
  host: Host,
  root: string,
  entries: readonly Entry[],
  budget?: number,
): Promise<string> {
  const [info, { here }] = await Promise.all([coderInfo(host), whereIs(host, root)])
  const globs = info.non_accessible_globs ?? []
  // Base paths can lie in one another: a match from any of them counts, and
  // one from the whole path too.
  const bases = [[], ...info.base_paths.map((base) => [base])]
  const isProtected = (path: string) => bases.some((base) => isProtectedPath(path, globs, here, base))
  const open = entries.filter(({ path, renameFrom }) => !isProtected(path) && !(renameFrom && isProtected(renameFrom)))
  const hidden = entries.filter((entry) => !open.includes(entry)).map(({ path }) => path)
  const shown = open.length === 0 ? '' : await gitDescribeChanges(host, root, open, budget, hidden)
  const list = hidden.map((path) => `- ${path}\n`).join('')
  const names = hidden.length === 0 ? '' : `\n\nChanged too, but not shown here:\n${list}`
  const text = `${shown}${names}`.trim()
  // Such as an edit that was staged and then taken back.
  if (text === '') throw new Error('There are no changes to write about.')
  return text
}

/** Everything uncommitted, outside the open folder too: a stash and a new
    branch take the whole checkout along. */
async function describeAll(host: Host, root: string, untracked: boolean): Promise<string> {
  const { top } = await whereIs(host, root)
  const state = await gitChanges(host, top)
  if (state.kind !== 'ready') throw new Error("The changes can't be read right now.")
  const entries = state.changes
    .filter(({ status }) => untracked || status !== 'untracked')
    .map(({ path, status, from }) => ({ path, status, renameFrom: from }))
  return describeChanges(host, top, entries, DIFF_BUDGET)
}

/** The message of a stash of `entries`, or of everything uncommitted. */
export async function writeStashMessage(
  host: Host,
  root: string,
  what: readonly Entry[] | { untracked: boolean },
  revision?: Revision,
): Promise<string> {
  const changes =
    'untracked' in what
      ? await describeAll(host, root, what.untracked)
      : await describeChanges(host, root, what, DIFF_BUDGET)
  return ask(host, root, 'shell::scm::stash-message', `The changes set aside:\n${changes}`, revision)
}

/** The names somebody chose last, for the repository's style. */
async function recentBranches(host: Host, root: string): Promise<string> {
  const out = await git(host, root, [
    READ_ONLY,
    'for-each-ref',
    '--sort=-committerdate',
    `--count=${RECENT_BRANCHES}`,
    '--format=%(refname:short)',
    'refs/heads',
  ])
  const names = out.exit_code === 0 ? out.stdout.split('\n').filter(Boolean) : []
  return names.length === 0 ? '' : `Recent branch names in this repository:\n${names.map((n) => `- ${n}\n`).join('')}\n`
}

async function writeBranchName(host: Host, root: string, about: string, revision?: Revision): Promise<string> {
  const recent = await recentBranches(host, root)
  return ask(host, root, 'shell::scm::branch-name', `${recent}What the branch is for:\n${about}`, revision)
}

/** For a branch that starts here and takes the uncommitted changes along. */
export async function writeBranchForChanges(host: Host, root: string, revision?: Revision): Promise<string> {
  const changes = await describeAll(host, root, true)
  return writeBranchName(host, root, changes, revision)
}

export function writeBranchForCommit(host: Host, root: string, subject: string, revision?: Revision): Promise<string> {
  return writeBranchName(host, root, subject, revision)
}

/** From the stash's message and the names of its files, not what is in them. */
export async function writeBranchForStash(
  host: Host,
  root: string,
  stash: Pick<GitStash, 'sha' | 'message'>,
  revision?: Revision,
): Promise<string> {
  const files = await gitStashFiles(host, root, stash.sha)
  const names = files.slice(0, 50).map(({ path }) => `- ${path}`)
  return writeBranchName(host, root, [stash.message, 'Its files:', ...names].join('\n'), revision)
}

/** The branches a branch's own commits aren't on. Patterns, because git takes
    one that matches nothing, but not the name of a branch that isn't there. */
function trunks(branch: string, defaultBranch: string | null): string[] {
  const names = new Set([defaultBranch ?? 'main', 'main', 'master'])
  if (defaultBranch !== null && branch !== defaultBranch) names.delete(branch)
  return [
    '--glob=refs/remotes/*/HEAD',
    ...[...names].flatMap((name) => [`--glob=refs/[h]eads/${name}`, `--glob=refs/remotes/*/${name}`]),
  ]
}

/** From the subjects of its commits that the default branch doesn't have. */
export async function writeBranchForItsCommits(
  host: Host,
  root: string,
  branch: string,
  defaultBranch: string | null,
  revision?: Revision,
): Promise<string> {
  const out = await git(host, root, [
    READ_ONLY,
    'log',
    '--max-count=20',
    '--format=%s',
    `refs/heads/${branch}`,
    '--not',
    ...trunks(branch, defaultBranch),
    '--',
  ])
  const subjects = out.exit_code === 0 ? out.stdout.trim() : ''
  if (subjects === '') throw new Error('The branch has no commits of its own to name it after.')
  return writeBranchName(host, root, subjects, revision)
}
