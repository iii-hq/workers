/* Where a branch pushes, and Commit and Push. By git's own rules, since a
   branch often tracks another one: made from `origin/main` it tracks that,
   and still isn't meant to go into it. */

import type { Host } from '@iii-dev/console-ui'
import { failure, git, run } from './git-actions'

/** The same cap as a commit's: a push can take a while. */
const PUSH_TIMEOUT_MS = 120_000

export interface Upstream {
  remote: string
  /** The branch's ref on the remote, `refs/heads/…`. */
  ref: string
  /** Its remote-tracking name, `origin/main`. */
  name: string
}

export async function upstreamOf(host: Host, cwd: string, branch: string): Promise<Upstream | null> {
  const out = await run(
    host,
    cwd,
    [
      'for-each-ref',
      '--format=%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:short)',
      `refs/heads/${branch}`,
    ],
    'git for-each-ref',
  )
  const [remote = '', ref = '', name = ''] = out.stdout.trim().split('\0')
  return remote !== '' && ref !== '' ? { remote, ref, name } : null
}

export interface PushTarget extends Upstream {
  /** The branch has no upstream yet: the push sets this one. */
  setUpstream: boolean
  /** Commits the remote lacks, when its side is known. */
  ahead: number | null
  /** What the branch tracks, when the push goes somewhere else. */
  tracks: string | null
  /** This clone doesn't fetch what the branch tracks: a pull request's
      `refs/pull/12/head`, or another branch in a single-branch clone. */
  unfetched?: boolean
}

/** The remote `branch` pushes to: the one its settings name (`pushRemote`,
    `remote.pushDefault`, its upstream's), else `origin`, else the only one.
    Several with none of these are never guessed between. */
async function pushRemote(host: Host, cwd: string, branch: string): Promise<string> {
  const named = await run(
    host,
    cwd,
    ['for-each-ref', '--format=%(push:remotename)', `refs/heads/${branch}`],
    'git for-each-ref',
  )
  const remote = named.stdout.trim()
  // `.` is this repository itself: the branch tracks a local one.
  if (remote !== '' && remote !== '.') return remote
  const remotes = (await run(host, cwd, ['remote'], 'git remote')).stdout.split('\n').filter((line) => line !== '')
  if (remotes.includes('origin')) return 'origin'
  if (remotes.length === 0) throw new Error('this repository has no remote to push to')
  if (remotes.length === 1) return remotes[0]
  throw new Error(
    `this repository has several remotes (${remotes.join(', ')}) and none is called origin: name the one to push to with git config remote.pushDefault <remote>`,
  )
}

/** Where `branch` pushes: to the branch of its own name, which becomes its
    upstream when it has none. An upstream of another name only takes it when
    the person has set `push.default` to `upstream`, or when its remote is an
    address: a pull request of somebody's fork, checked out to push to it. */
export async function pushTargetIn(host: Host, cwd: string, branch: string): Promise<PushTarget> {
  const [up, remote, mode, merge] = await Promise.all([
    upstreamOf(host, cwd, branch),
    pushRemote(host, cwd, branch),
    git(host, cwd, ['config', 'push.default']),
    git(host, cwd, ['config', `branch.${branch}.merge`]),
  ])
  const own = `refs/heads/${branch}`
  const followed = merge.stdout.trim()
  // git names no upstream for an address, although the branch has one.
  if (up === null && followed !== '' && /[:/]/.test(remote)) {
    const address = remote.replace(/\/\/[^/@]*@/, '//')
    const name = `${followed.replace(/^refs\/heads\//, '')} at ${address}`
    return { remote, ref: followed, name, setUpstream: false, ahead: null, tracks: null }
  }
  const intoUpstream = ['upstream', 'tracking'].includes(mode.stdout.trim())
  const isUpstream = up !== null && up.remote === remote && (up.ref === own || intoUpstream)
  const target = isUpstream ? up : { remote, ref: own, name: `${remote}/${branch}` }
  // Its setting is not to be replaced, only because git has no name for it here.
  const unfetched = up === null && followed !== '' && followed !== own
  const count = await git(host, cwd, ['rev-list', '--count', `refs/remotes/${target.name}..${own}`])
  return {
    ...target,
    setUpstream: up === null && followed === '',
    ahead: up !== null && count.exit_code === 0 ? Number(count.stdout.trim()) : null,
    tracks: isUpstream ? null : (up?.name ?? (unfetched ? followed.replace(/^refs\/(heads\/)?/, '') : null)),
    unfetched,
  }
}

/** The arguments that push `branch` to `target`, never forced. */
export const pushArgs = (branch: string, target: PushTarget): string[] => [
  'push',
  ...(target.setUpstream ? ['--set-upstream'] : []),
  target.remote,
  `refs/heads/${branch}:${target.ref}`,
]

/** `git push` of the current branch, so that all its settings count. Where git
    asks where to (no upstream, one of another name, several remotes), it goes
    to its {@link pushTargetIn}, whose name comes back. */
export async function gitPush(host: Host, root: string): Promise<string | null> {
  const out = await git(host, root, ['push'], PUSH_TIMEOUT_MS)
  const message = failure(out, 'git push')
  if (message === null) return null
  const asks =
    /has no upstream branch|no upstream configured|no configured push destination|does not match\s+the name of your current branch/i
  if (!asks.test(out.stderr)) throw new Error(message)
  // Not `--short`: with a tag of the same name that says `heads/v2`.
  const head = (await run(host, root, ['symbolic-ref', 'HEAD'], 'git symbolic-ref')).stdout.trim()
  const branch = head.replace(/^refs\/heads\//, '')
  const target = await pushTargetIn(host, root, branch)
  // Under another name, or away from what it tracks without a word of git's
  // here, only where the person sees it first, in the menu.
  if (target.unfetched || target.ref !== `refs/heads/${branch}`) throw new Error(message)
  await run(host, root, pushArgs(branch, target), 'git push', PUSH_TIMEOUT_MS)
  return target.name
}
